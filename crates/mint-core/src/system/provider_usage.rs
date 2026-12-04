//! Unified subscription quota & usage inspector for OAuth and CLI-bridge providers.
//!
//! Deep module with a small interface (`fetch_provider_usage(config, force_refresh)`)
//! and a 60-second in-memory TTL cache so TUI `/usage`, `mint usage`, Desktop IPC,
//! and Web API share one authoritative, fast view of remaining quota windows.

use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::MintConfig;
use crate::provider_auth::{
    auth_method_for_provider, find_binary_on_path_pub, load_stored_token,
    read_codex_cli_credentials, resolve_oauth_token,
};

const OPENAI_WHAM_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const CACHE_TTL: Duration = Duration::from_secs(60);

static USAGE_CACHE: LazyLock<Mutex<Option<(Instant, ProviderUsageReport)>>> =
    LazyLock::new(|| Mutex::new(None));

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsageReport {
    pub providers: Vec<ProviderQuotaCard>,
    pub fetched_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderQuotaCard {
    pub provider: String,
    pub label: String,
    pub auth_method: String,
    pub source: String,
    pub groups: Vec<UsageGroup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageGroup {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub buckets: Vec<UsageBucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageBucket {
    pub id: String,
    pub name: String,
    /// `"5h"`, `"weekly"`, or `"local"`.
    pub window: String,
    /// Remaining quota fraction in `0.0..=1.0`.
    pub remaining_fraction: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_in_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Fetches quota usage across connected OAuth / CLI providers, serving a cached
/// snapshot for up to 60 seconds unless `force_refresh` is true.
pub async fn fetch_provider_usage(
    config: &MintConfig,
    force_refresh: bool,
) -> ProviderUsageReport {
    if !force_refresh {
        if let Ok(guard) = USAGE_CACHE.lock() {
            if let Some((ts, ref cached)) = *guard {
                if ts.elapsed() < CACHE_TTL {
                    return cached.clone();
                }
            }
        }
    }

    let mut providers = Vec::new();
    let now = Utc::now();

    // 1. Google Antigravity (`agy usage --json`) — fetch when `agy` is installed
    //    (either active on gemini cli mode or available on PATH).
    if find_binary_on_path_pub("agy").is_some() {
        let method = auth_method_for_provider(config, "gemini").as_str().to_string();
        let card = tokio::task::spawn_blocking(move || fetch_agy_usage_card(&method, now))
            .await
            .unwrap_or_else(|e| ProviderQuotaCard {
                provider: "gemini".into(),
                label: "Antigravity (agy)".into(),
                auth_method: "cli".into(),
                source: "agy_cli".into(),
                groups: Vec::new(),
                error: Some(format!("Failed to query agy usage: {e}")),
            });
        providers.push(card);
    }

    // 2. OpenAI (ChatGPT Subscription / Codex OAuth) — fetch when an OAuth session exists.
    if load_stored_token("openai").is_some() || read_codex_cli_credentials().is_some() {
        let method = auth_method_for_provider(config, "openai").as_str().to_string();
        let card = fetch_openai_wham_usage_card(&method, now).await;
        providers.push(card);
    }

    let report = ProviderUsageReport {
        providers,
        fetched_at: now_unix_secs(),
    };

    if let Ok(mut guard) = USAGE_CACHE.lock() {
        *guard = Some((Instant::now(), report.clone()));
    }

    report
}

fn fetch_agy_usage_card(auth_method: &str, now: DateTime<Utc>) -> ProviderQuotaCard {
    let output = match Command::new("agy").args(["usage", "--json"]).output() {
        Ok(o) => o,
        Err(e) => {
            return ProviderQuotaCard {
                provider: "gemini".into(),
                label: "Antigravity (agy)".into(),
                auth_method: auth_method.to_string(),
                source: "agy_cli".into(),
                groups: Vec::new(),
                error: Some(format!("Failed to run `agy usage --json`: {e}")),
            };
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return ProviderQuotaCard {
            provider: "gemini".into(),
            label: "Antigravity (agy)".into(),
            auth_method: auth_method.to_string(),
            source: "agy_cli".into(),
            groups: Vec::new(),
            error: Some(if stderr.is_empty() {
                format!("`agy usage --json` exited with {}", output.status)
            } else {
                stderr
            }),
        };
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    match parse_agy_usage_json(&stdout, now) {
        Ok(groups) => ProviderQuotaCard {
            provider: "gemini".into(),
            label: "Antigravity (agy)".into(),
            auth_method: auth_method.to_string(),
            source: "agy_cli".into(),
            groups,
            error: None,
        },
        Err(err) => ProviderQuotaCard {
            provider: "gemini".into(),
            label: "Antigravity (agy)".into(),
            auth_method: auth_method.to_string(),
            source: "agy_cli".into(),
            groups: Vec::new(),
            error: Some(err),
        },
    }
}

pub(crate) fn parse_agy_usage_json(
    raw: &str,
    now: DateTime<Utc>,
) -> Result<Vec<UsageGroup>, String> {
    let val: Value = serde_json::from_str(raw.trim())
        .map_err(|e| format!("Invalid JSON from `agy usage --json`: {e}"))?;
    let groups_arr = val
        .pointer("/command/data/groups")
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing `command.data.groups` in `agy usage --json` output".to_string())?;

    let mut groups = Vec::new();
    for g in groups_arr {
        let raw_name = g
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Models");
        // Scope `agy` quota groups explicitly under Antigravity so `Claude and GPT models`
        // (partner models routed through agy) never collides with direct Anthropic Claude
        // or OpenAI ChatGPT subscriptions.
        let name = if raw_name.eq_ignore_ascii_case("Claude and GPT models") {
            "Antigravity (agy) · Claude & GPT Models".to_string()
        } else if raw_name.to_ascii_lowercase().starts_with("antigravity") {
            raw_name.to_string()
        } else {
            format!("Antigravity (agy) · {raw_name}")
        };
        let description = g
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut buckets = Vec::new();
        if let Some(arr) = g.get("buckets").and_then(Value::as_array) {
            for b in arr {
                let id = b
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let bname = b
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Limit Remaining")
                    .to_string();
                let window = b
                    .get("window")
                    .and_then(Value::as_str)
                    .unwrap_or("5h")
                    .to_string();
                let remaining_fraction = b
                    .get("remaining_fraction")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0);
                let raw_reset = b.get("reset_time").and_then(Value::as_str);
                let (reset_time, reset_in_label) = parse_and_format_reset_iso(raw_reset, now);
                let detail = b
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                buckets.push(UsageBucket {
                    id,
                    name: bname,
                    window,
                    remaining_fraction,
                    reset_time,
                    reset_in_label,
                    detail,
                });
            }
        }
        groups.push(UsageGroup {
            name,
            description,
            buckets,
        });
    }
    Ok(groups)
}

async fn fetch_openai_wham_usage_card(auth_method: &str, now: DateTime<Utc>) -> ProviderQuotaCard {
    let client = crate::HTTP_CLIENT.clone();
    let record = match resolve_oauth_token(&client, "openai").await {
        Ok(r) => r,
        Err(e) => {
            return ProviderQuotaCard {
                provider: "openai".into(),
                label: "ChatGPT / Codex".into(),
                auth_method: auth_method.to_string(),
                source: "openai_oauth".into(),
                groups: Vec::new(),
                error: Some(e.to_string()),
            };
        }
    };

    let mut req = client
        .get(OPENAI_WHAM_USAGE_URL)
        .bearer_auth(&record.access_token)
        .header("originator", "mint_agent");
    if let Some(acct) = record.account_id.as_deref().filter(|s| !s.trim().is_empty()) {
        req = req.header("chatgpt-account-id", acct);
    }

    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            return ProviderQuotaCard {
                provider: "openai".into(),
                label: "ChatGPT / Codex".into(),
                auth_method: auth_method.to_string(),
                source: record.source,
                groups: Vec::new(),
                error: Some(format!("Failed to query ChatGPT usage: {e}")),
            };
        }
    };

    if !resp.status().is_success() {
        let status = resp.status();
        return ProviderQuotaCard {
            provider: "openai".into(),
            label: "ChatGPT / Codex".into(),
            auth_method: auth_method.to_string(),
            source: record.source,
            groups: Vec::new(),
            error: Some(format!("ChatGPT usage endpoint returned HTTP {status}")),
        };
    }

    let payload: Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => {
            return ProviderQuotaCard {
                provider: "openai".into(),
                label: "ChatGPT / Codex".into(),
                auth_method: auth_method.to_string(),
                source: record.source,
                groups: Vec::new(),
                error: Some(format!("Invalid JSON from ChatGPT usage endpoint: {e}")),
            };
        }
    };

    let groups = parse_openai_wham_usage_json(&payload, now);
    ProviderQuotaCard {
        provider: "openai".into(),
        label: "ChatGPT / Codex".into(),
        auth_method: auth_method.to_string(),
        source: record.source,
        groups,
        error: None,
    }
}

pub(crate) fn parse_openai_wham_usage_json(val: &Value, now: DateTime<Utc>) -> Vec<UsageGroup> {
    let mut buckets = Vec::new();
    let rate_limit = val.get("rate_limit").unwrap_or(val);

    if let Some(secondary) = rate_limit.get("secondary_window").filter(|w| w.is_object()) {
        buckets.push(parse_wham_window(
            secondary,
            "openai-secondary",
            "Weekly Limit Remaining",
            "weekly",
            now,
        ));
    }
    if let Some(primary) = rate_limit.get("primary_window").filter(|w| w.is_object()) {
        buckets.push(parse_wham_window(
            primary,
            "openai-primary",
            "Five Hour Limit Remaining",
            "5h",
            now,
        ));
    }

    if buckets.is_empty() {
        return Vec::new();
    }

    let plan_raw = val
        .get("plan_type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let group_name = match plan_raw {
        Some(p) => {
            let mut chars = p.chars();
            let titled = match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => p.to_string(),
            };
            format!("ChatGPT / Codex ({titled})")
        }
        None => "ChatGPT / Codex Models".to_string(),
    };

    vec![UsageGroup {
        name: group_name,
        description: plan_raw.map(|p| format!("ChatGPT {p} plan")),
        buckets,
    }]
}

fn infer_wham_window_label(
    limit_window_secs: Option<i64>,
    fallback_window: &str,
    fallback_name: &str,
) -> (String, String) {
    let Some(secs) = limit_window_secs.filter(|&s| s > 0) else {
        return (fallback_window.to_string(), fallback_name.to_string());
    };
    if secs >= 2_000_000 {
        ("monthly".into(), "Monthly Limit Remaining".into())
    } else if secs >= 432_000 {
        ("weekly".into(), "Weekly Limit Remaining".into())
    } else if secs >= 72_000 {
        ("daily".into(), "Daily Limit Remaining".into())
    } else if secs >= 14_400 {
        ("5h".into(), "Five Hour Limit Remaining".into())
    } else {
        (fallback_window.to_string(), fallback_name.to_string())
    }
}

fn parse_wham_window(
    win: &Value,
    id: &str,
    default_name: &str,
    default_window: &str,
    now: DateTime<Utc>,
) -> UsageBucket {
    let used_pct = win
        .get("used_percent")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .clamp(0.0, 100.0);
    let remaining_fraction = (1.0 - used_pct / 100.0).clamp(0.0, 1.0);

    let reset_secs = win
        .get("reset_after_seconds")
        .and_then(Value::as_i64)
        .or_else(|| {
            win.get("reset_at")
                .and_then(Value::as_i64)
                .map(|ts| ts - now.timestamp())
        });

    let limit_secs = win
        .get("limit_window_seconds")
        .and_then(Value::as_i64)
        .or(reset_secs);
    let (window, name) = infer_wham_window_label(limit_secs, default_window, default_name);

    let (reset_time, reset_in_label) = match reset_secs {
        Some(secs) if secs > 0 => {
            let target = now + chrono::Duration::seconds(secs);
            (
                Some(target.to_rfc3339()),
                Some(format_countdown_secs(secs)),
            )
        }
        _ => (None, None),
    };

    UsageBucket {
        id: id.into(),
        name,
        window,
        remaining_fraction,
        reset_time,
        reset_in_label,
        detail: None,
    }
}

fn parse_and_format_reset_iso(
    raw: Option<&str>,
    now: DateTime<Utc>,
) -> (Option<String>, Option<String>) {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return (None, None);
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(s) else {
        return (None, None);
    };
    let utc = parsed.with_timezone(&Utc);
    // Ignore Unix epoch sentinel (`1970-01-01T00:00:00Z`) returned when window is untouched (100%).
    if utc.timestamp() <= 86_400 {
        return (None, None);
    }
    let delta_secs = (utc - now).num_seconds();
    if delta_secs <= 0 {
        return (Some(s.to_string()), Some("Resets soon".to_string()));
    }
    (Some(s.to_string()), Some(format_countdown_secs(delta_secs)))
}

pub(crate) fn format_countdown_secs(secs: i64) -> String {
    if secs < 60 {
        return "Resets in < 1m".to_string();
    }
    let total_mins = secs / 60;
    let days = total_mins / (60 * 24);
    let hours = (total_mins % (60 * 24)) / 60;
    let mins = total_mins % 60;
    if days > 0 {
        format!("Resets in {days}d {hours}h")
    } else if hours > 0 {
        format!("Resets in {hours}h {mins}m")
    } else {
        format!("Resets in {mins}m")
    }
}

/// Renders a clean Markdown + ASCII progress bar report for `/usage` and `mint usage`.
pub fn format_usage_markdown(report: &ProviderUsageReport) -> String {
    if report.providers.is_empty() {
        return "No OAuth or CLI subscription providers detected yet.\n\nSign in via `/auth login openai` or install `agy` CLI to view subscription quota usage.".to_string();
    }

    let mut lines = vec!["### Subscription Quota Usage".to_string(), String::new()];
    for card in &report.providers {
        lines.push(format!("#### {} (`{}`)", card.label, card.source));
        if let Some(err) = &card.error {
            lines.push(format!("⚠️ {err}"));
            lines.push(String::new());
            continue;
        }
        for group in &card.groups {
            lines.push(format!("**{}**", group.name));
            for b in &group.buckets {
                let pct = (b.remaining_fraction * 100.0).round() as u32;
                let filled = ((b.remaining_fraction * 10.0).round() as usize).min(10);
                let bar = format!("{}{}", "█".repeat(filled), "░".repeat(10 - filled));
                let reset = b
                    .reset_in_label
                    .as_deref()
                    .map(|r| format!(" · {r}"))
                    .unwrap_or_default();
                lines.push(format!("- **{}**: `{bar}` **{pct}%**{reset}", b.name));
            }
            lines.push(String::new());
        }
    }
    lines.push("_Tip: run `/usage refresh` to fetch fresh quota numbers, or `/usage stats [7d|30d|all]` for token & cost analytics._".to_string());
    lines.join("\n")
}

/// Queries historical usage analytics from `MemoryStore`.
pub fn get_usage_analytics(
    days: u32,
    provider_filter: Option<&str>,
) -> crate::memory::UsageAnalyticsReport {
    crate::MemoryStore::open_default()
        .and_then(|store| store.query_usage_analytics(days, provider_filter))
        .unwrap_or_else(|_| crate::memory::UsageAnalyticsReport {
            days,
            total_cost_usd: 0.0,
            total_sessions: 0,
            total_turns: 0,
            totals: Default::default(),
            by_provider: Vec::new(),
            daily: Vec::new(),
        })
}

fn format_compact_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Renders a Markdown summary of historical token & cost analytics for `/usage stats` and `mint usage --stats`.
pub fn format_analytics_markdown(report: &crate::memory::UsageAnalyticsReport) -> String {
    let window_label = if report.days == 0 {
        "All time".to_string()
    } else {
        format!("Last {} days", report.days)
    };
    if report.total_turns == 0 {
        return format!(
            "### Usage Analytics ({window_label})\n\nNo usage events recorded yet. Send a few messages and check back!"
        );
    }

    let mut lines = vec![
        format!("### Usage Analytics ({window_label})"),
        String::new(),
        format!(
            "**Estimated API Equivalent:** `US${:.2}` · **{}** sessions · **{}** turns · **{}** tokens",
            report.total_cost_usd,
            report.total_sessions,
            report.total_turns,
            format_compact_tokens(report.totals.total_tokens)
        ),
        String::new(),
        "| Provider | Est. Cost (USD) | Share | Tokens | Turns |".to_string(),
        "| --- | ---: | ---: | ---: | ---: |".to_string(),
    ];

    for p in &report.by_provider {
        lines.push(format!(
            "| **{}** | US${:.2} | {:.1}% | {} | {} |",
            p.label,
            p.cost_usd,
            p.cost_share_pct,
            format_compact_tokens(p.total_tokens),
            p.turns
        ));
    }

    lines.push(String::new());
    lines.push(format!(
        "**Totals:** Input `{}` · Output `{}` · Cached `{}` · Thinking `{}`",
        format_compact_tokens(report.totals.input_tokens),
        format_compact_tokens(report.totals.output_tokens),
        format_compact_tokens(report.totals.cached_tokens),
        format_compact_tokens(report.totals.thinking_tokens),
    ));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_usage_json_with_epoch_suppression() {
        let raw = r#"{
            "status":"SUCCESS",
            "command":{
                "name":"usage",
                "data":{
                    "groups":[
                        {
                            "name":"Gemini Models",
                            "description":"Gemini group",
                            "buckets":[
                                {"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.6076,"reset_time":"2026-12-08T06:40:30Z"},
                                {"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":0.8401,"reset_time":"2026-12-04T12:28:48Z"}
                            ]
                        },
                        {
                            "name":"Claude and GPT models",
                            "buckets":[
                                {"id":"3p-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"}
                            ]
                        }
                    ]
                }
            }
        }"#;
        let now = DateTime::parse_from_rfc3339("2026-12-04T08:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let groups = parse_agy_usage_json(raw, now).expect("should parse agy json");
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].name, "Antigravity (agy) · Gemini Models");
        assert_eq!(groups[1].name, "Antigravity (agy) · Claude & GPT Models");
        assert_eq!(groups[0].buckets.len(), 2);
        assert!((groups[0].buckets[0].remaining_fraction - 0.6076).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[0].reset_in_label.as_deref(),
            Some("Resets in 3d 22h")
        );
        assert_eq!(
            groups[0].buckets[1].reset_in_label.as_deref(),
            Some("Resets in 3h 58m")
        );
        // Epoch sentinel should be suppressed!
        assert_eq!(groups[1].buckets[0].reset_time, None);
        assert_eq!(groups[1].buckets[0].reset_in_label, None);
    }

    #[test]
    fn parses_openai_wham_usage_json() {
        let payload = serde_json::json!({
            "plan_type": "plus",
            "rate_limit": {
                "primary_window": { "used_percent": 15.0, "limit_window_seconds": 18000, "reset_after_seconds": 14460 },
                "secondary_window": { "used_percent": 39.0, "limit_window_seconds": 604800, "reset_after_seconds": 338400 }
            }
        });
        let now = DateTime::parse_from_rfc3339("2026-12-04T08:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let groups = parse_openai_wham_usage_json(&payload, now);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "ChatGPT / Codex (Plus)");
        assert_eq!(groups[0].buckets.len(), 2);
        assert_eq!(groups[0].buckets[0].name, "Weekly Limit Remaining");
        assert!((groups[0].buckets[0].remaining_fraction - 0.61).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[0].reset_in_label.as_deref(),
            Some("Resets in 3d 22h")
        );
        assert_eq!(groups[0].buckets[1].name, "Five Hour Limit Remaining");
        assert!((groups[0].buckets[1].remaining_fraction - 0.85).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[1].reset_in_label.as_deref(),
            Some("Resets in 4h 1m")
        );

        let free_payload = serde_json::json!({
            "plan_type": "free",
            "rate_limit": {
                "primary_window": { "used_percent": 0.0, "limit_window_seconds": 2592000, "reset_after_seconds": 2592000 }
            }
        });
        let free_groups = parse_openai_wham_usage_json(&free_payload, now);
        assert_eq!(free_groups[0].name, "ChatGPT / Codex (Free)");
        assert_eq!(free_groups[0].buckets[0].window, "monthly");
        assert_eq!(free_groups[0].buckets[0].name, "Monthly Limit Remaining");
    }

    #[test]
    fn formats_reset_countdown_cleanly() {
        assert_eq!(format_countdown_secs(30), "Resets in < 1m");
        assert_eq!(format_countdown_secs(1800), "Resets in 30m");
        assert_eq!(format_countdown_secs(14460), "Resets in 4h 1m");
        assert_eq!(format_countdown_secs(338400), "Resets in 3d 22h");
    }
}
