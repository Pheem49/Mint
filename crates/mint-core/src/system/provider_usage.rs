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
        let name = g
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Models")
            .to_string();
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
            "openai-weekly",
            "Weekly Limit Remaining",
            "weekly",
            now,
        ));
    }
    if let Some(primary) = rate_limit.get("primary_window").filter(|w| w.is_object()) {
        buckets.push(parse_wham_window(
            primary,
            "openai-5h",
            "Five Hour Limit Remaining",
            "5h",
            now,
        ));
    }

    if buckets.is_empty() {
        return Vec::new();
    }

    let plan_type = val
        .get("plan_type")
        .and_then(Value::as_str)
        .map(|p| format!("ChatGPT {p} plan"));

    vec![UsageGroup {
        name: "ChatGPT / Codex Models".into(),
        description: plan_type,
        buckets,
    }]
}

fn parse_wham_window(
    win: &Value,
    id: &str,
    name: &str,
    window: &str,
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
        name: name.into(),
        window: window.into(),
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
    lines.push("_Tip: run `/usage refresh` to fetch fresh quota numbers._".to_string());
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
        assert_eq!(groups[0].name, "Gemini Models");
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
                "primary_window": { "used_percent": 15.0, "reset_after_seconds": 14460 },
                "secondary_window": { "used_percent": 39.0, "reset_after_seconds": 338400 }
            }
        });
        let now = DateTime::parse_from_rfc3339("2026-12-04T08:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let groups = parse_openai_wham_usage_json(&payload, now);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].buckets.len(), 2);
        assert!((groups[0].buckets[0].remaining_fraction - 0.61).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[0].reset_in_label.as_deref(),
            Some("Resets in 3d 22h")
        );
        assert!((groups[0].buckets[1].remaining_fraction - 0.85).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[1].reset_in_label.as_deref(),
            Some("Resets in 4h 1m")
        );
    }

    #[test]
    fn formats_reset_countdown_cleanly() {
        assert_eq!(format_countdown_secs(30), "Resets in < 1m");
        assert_eq!(format_countdown_secs(1800), "Resets in 30m");
        assert_eq!(format_countdown_secs(14460), "Resets in 4h 1m");
        assert_eq!(format_countdown_secs(338400), "Resets in 3d 22h");
    }
}
