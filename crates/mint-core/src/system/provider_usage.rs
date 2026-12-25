//! Unified subscription quota & usage inspector for OAuth and CLI-bridge providers.
//!
//! Deep module with a small interface (`fetch_provider_usage(config, force_refresh)`)
//! and a 60-second in-memory TTL cache so TUI `/usage`, `mint usage`, Desktop IPC,
//! and Web API share one authoritative, fast view of remaining quota windows.

use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::MintConfig;
use crate::provider_auth::{ProviderAuthMethod, auth_method_for_provider, find_binary_on_path_pub};
use crate::system::cli_probe::{CLI_PROBE_TIMEOUT, run_cli_output_with_timeout};
use crate::system::codex_app_server::{CodexRpcError, call_codex_rpc};

const CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
struct UsageCacheKey {
    gemini_method: String,
    anthropic_method: String,
    openai_method: String,
    opencode_method: String,
}

static USAGE_CACHE: LazyLock<Mutex<Option<(Instant, UsageCacheKey, ProviderUsageReport)>>> =
    LazyLock::new(|| Mutex::new(None));

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClaudeRateLimitWindow {
    pub utilization: f64,
    #[serde(default)]
    pub resets_at: Option<i64>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClaudeRateLimitSnapshot {
    #[serde(default)]
    pub five_hour: Option<ClaudeRateLimitWindow>,
    #[serde(default)]
    pub seven_day: Option<ClaudeRateLimitWindow>,
    pub captured_at: i64,
}

static CLAUDE_RATE_LIMIT_CACHE: LazyLock<Mutex<Option<ClaudeRateLimitSnapshot>>> =
    LazyLock::new(|| Mutex::new(None));

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsageReport {
    pub providers: Vec<ProviderQuotaCard>,
    pub fetched_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CliUsageWindowSummary {
    pub label: String,
    pub sessions: u64,
    pub prompts: u64,
    pub steps: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_tokens: u64,
    pub cache_hit_pct: f64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CliUsageModelRow {
    pub model: String,
    pub steps: u64,
    pub total_tokens: u64,
    pub cache_hit_pct: f64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CliUsageSummary {
    pub today: CliUsageWindowSummary,
    pub last_7d: CliUsageWindowSummary,
    #[serde(default)]
    pub top_models: Vec<CliUsageModelRow>,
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
    pub stats: Option<CliUsageSummary>,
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

fn usage_cache_key(config: &MintConfig) -> UsageCacheKey {
    UsageCacheKey {
        gemini_method: auth_method_for_provider(config, "gemini")
            .as_str()
            .to_string(),
        anthropic_method: auth_method_for_provider(config, "anthropic")
            .as_str()
            .to_string(),
        openai_method: auth_method_for_provider(config, "openai")
            .as_str()
            .to_string(),
        opencode_method: auth_method_for_provider(config, "opencode")
            .as_str()
            .to_string(),
    }
}

fn read_cached_usage(
    cache: &Mutex<Option<(Instant, UsageCacheKey, ProviderUsageReport)>>,
    key: &UsageCacheKey,
) -> Option<ProviderUsageReport> {
    cache.lock().ok().and_then(|guard| {
        guard.as_ref().and_then(|(ts, cached_key, report)| {
            if ts.elapsed() < CACHE_TTL && cached_key == key {
                Some(report.clone())
            } else {
                None
            }
        })
    })
}

/// Fetches quota usage across connected OAuth / CLI providers, serving a cached
/// snapshot for up to 60 seconds unless `force_refresh` is true or the active
/// Gemini/OpenAI auth mode changed.
pub async fn fetch_provider_usage(config: &MintConfig, force_refresh: bool) -> ProviderUsageReport {
    let cache_key = usage_cache_key(config);
    if !force_refresh {
        if let Some(cached) = read_cached_usage(&USAGE_CACHE, &cache_key) {
            return cached;
        }
    }

    let mut providers = Vec::new();
    let now = Utc::now();

    let has_agy = find_binary_on_path_pub("agy").is_some();
    let claude_bin = crate::provider_auth::resolve_installed_cli_binary("anthropic")
        .map(|(_, path)| path.to_string_lossy().to_string());
    let has_codex = find_binary_on_path_pub("codex").is_some();
    let opencode_bin = crate::provider_auth::resolve_installed_cli_binary("opencode")
        .map(|(_, path)| path.to_string_lossy().to_string());
    let gemini_method = cache_key.gemini_method.clone();
    let anthropic_auth = auth_method_for_provider(config, "anthropic");
    let anthropic_method = cache_key.anthropic_method.clone();
    let anthropic_cli_active = anthropic_auth == ProviderAuthMethod::Cli;
    let openai_auth = auth_method_for_provider(config, "openai");
    let openai_method = cache_key.openai_method.clone();
    let openai_cli_active = openai_auth == ProviderAuthMethod::Cli;
    let opencode_method = cache_key.opencode_method.clone();

    let agy_fut = async {
        if !has_agy {
            return None;
        }
        Some(fetch_agy_usage_card(&gemini_method, now).await)
    };

    let claude_fut = async {
        let bin = claude_bin.as_deref()?;
        fetch_claude_cli_usage_card(bin, &anthropic_method, anthropic_cli_active, now).await
    };

    let codex_fut = async {
        if !has_codex {
            return None;
        }
        fetch_codex_cli_usage_card(&openai_method, openai_cli_active, now).await
    };

    let opencode_fut = async {
        let bin = opencode_bin.as_deref()?;
        Some(fetch_opencode_usage_card(bin, &opencode_method).await)
    };

    let (agy_card, claude_card, codex_card, opencode_card) =
        tokio::join!(agy_fut, claude_fut, codex_fut, opencode_fut);
    if let Some(card) = agy_card {
        providers.push(card);
    }
    if let Some(card) = claude_card {
        providers.push(card);
    }
    if let Some(card) = codex_card {
        providers.push(card);
    }
    if let Some(card) = opencode_card {
        providers.push(card);
    }

    let report = ProviderUsageReport {
        providers,
        fetched_at: now_unix_secs(),
    };

    if let Ok(mut guard) = USAGE_CACHE.lock() {
        *guard = Some((Instant::now(), cache_key, report.clone()));
    }

    report
}

async fn fetch_agy_usage_card(auth_method: &str, now: DateTime<Utc>) -> ProviderQuotaCard {
    let output =
        match run_cli_output_with_timeout("agy", &["usage", "--json"], CLI_PROBE_TIMEOUT).await {
            Ok(o) => o,
            Err(e) => {
                return ProviderQuotaCard {
                    provider: "gemini".into(),
                    label: "Antigravity (agy)".into(),
                    auth_method: auth_method.to_string(),
                    source: "agy_cli".into(),
                    groups: Vec::new(),
                    stats: None,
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
            stats: None,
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
            stats: None,
            error: None,
        },
        Err(err) => ProviderQuotaCard {
            provider: "gemini".into(),
            label: "Antigravity (agy)".into(),
            auth_method: auth_method.to_string(),
            source: "agy_cli".into(),
            groups: Vec::new(),
            stats: None,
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
        let raw_name = g.get("name").and_then(Value::as_str).unwrap_or("Models");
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

fn claude_rate_limit_cache_path() -> Option<std::path::PathBuf> {
    crate::system::config::mint_config_dir().map(|dir| dir.join("claude-rate-limit-cache.json"))
}

fn parse_claude_window_obj(val: &Value) -> Option<ClaudeRateLimitWindow> {
    let utilization = val.get("utilization").and_then(Value::as_f64)?;
    let resets_at = val
        .get("resetsAt")
        .or_else(|| val.get("resets_at"))
        .and_then(Value::as_i64);
    let status = val
        .get("status")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(ClaudeRateLimitWindow {
        utilization: utilization.clamp(0.0, 1.0),
        resets_at,
        status,
    })
}

pub(crate) fn parse_claude_rate_limit_event(
    val: &Value,
    captured_at: i64,
) -> Option<ClaudeRateLimitSnapshot> {
    if val.get("type").and_then(Value::as_str) != Some("rate_limit_event") {
        return None;
    }
    let info = val.get("rate_limit_info")?;

    let mut five_hour = info
        .pointer("/unifiedWindows/five_hour")
        .and_then(parse_claude_window_obj);
    let mut seven_day = info
        .pointer("/unifiedWindows/seven_day")
        .and_then(parse_claude_window_obj);

    // Fallback for older or single-window rate_limit_info payloads without `unifiedWindows`.
    if five_hour.is_none() && seven_day.is_none() {
        if let Some(win) = parse_claude_window_obj(info) {
            match info.get("rateLimitType").and_then(Value::as_str) {
                Some("seven_day") => seven_day = Some(win),
                _ => five_hour = Some(win),
            }
        }
    }

    if five_hour.is_none() && seven_day.is_none() {
        return None;
    }

    Some(ClaudeRateLimitSnapshot {
        five_hour,
        seven_day,
        captured_at,
    })
}

/// Captures a `rate_limit_event` emitted by `claude -p --output-format stream-json`,
/// storing the latest passive quota snapshot in memory and `~/.config/mint/claude-rate-limit-cache.json`.
pub(crate) fn record_claude_rate_limit_event(val: &Value) {
    let Some(snapshot) = parse_claude_rate_limit_event(val, now_unix_secs()) else {
        return;
    };
    if let Ok(mut guard) = CLAUDE_RATE_LIMIT_CACHE.lock() {
        *guard = Some(snapshot.clone());
    }
    // Invalidate the 60s usage report cache so `/usage` & Subscription Usage show the fresh numbers immediately.
    if let Ok(mut guard) = USAGE_CACHE.lock() {
        *guard = None;
    }
    if let Some(path) = claude_rate_limit_cache_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
            let _ = std::fs::write(&path, json);
        }
    }
}

fn load_claude_rate_limit_snapshot() -> Option<ClaudeRateLimitSnapshot> {
    if let Ok(guard) = CLAUDE_RATE_LIMIT_CACHE.lock() {
        if let Some(cached) = guard.as_ref() {
            return Some(cached.clone());
        }
    }
    let path = claude_rate_limit_cache_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let parsed: ClaudeRateLimitSnapshot = serde_json::from_str(&raw).ok()?;
    if let Ok(mut guard) = CLAUDE_RATE_LIMIT_CACHE.lock() {
        *guard = Some(parsed.clone());
    }
    Some(parsed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClaudeAuthStatusInfo {
    pub logged_in: bool,
    pub subscription_type: Option<String>,
}

pub(crate) fn parse_claude_auth_status_json(raw: &str) -> Option<ClaudeAuthStatusInfo> {
    let val: Value = serde_json::from_str(raw.trim()).ok()?;
    let logged_in = val
        .get("loggedIn")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let subscription_type = val
        .get("subscriptionType")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
        .map(str::to_string);
    Some(ClaudeAuthStatusInfo {
        logged_in,
        subscription_type,
    })
}

fn format_age_secs(secs: i64) -> String {
    if secs < 60 {
        return "just now".to_string();
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{mins}m ago");
    }
    let hours = mins / 60;
    if hours < 24 {
        return format!("{hours}h ago");
    }
    let days = hours / 24;
    format!("{days}d ago")
}

fn build_claude_bucket(
    id: &str,
    name: &str,
    window: &str,
    win: &ClaudeRateLimitWindow,
    now: DateTime<Utc>,
) -> UsageBucket {
    let now_ts = now.timestamp();
    let (remaining_fraction, reset_time, reset_in_label) = match win.resets_at {
        Some(ts) if ts > 86_400 => {
            let delta = ts - now_ts;
            let iso = DateTime::from_timestamp(ts, 0).map(|dt| dt.to_rfc3339());
            if delta <= 0 {
                // The quota window has already rolled over since the last captured turn.
                (1.0, iso, Some("Window reset".to_string()))
            } else {
                (
                    (1.0 - win.utilization).clamp(0.0, 1.0),
                    iso,
                    Some(format_countdown_secs(delta)),
                )
            }
        }
        _ => ((1.0 - win.utilization).clamp(0.0, 1.0), None, None),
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

pub(crate) fn build_claude_usage_groups(
    snapshot: &ClaudeRateLimitSnapshot,
    subscription_type: Option<&str>,
    now: DateTime<Utc>,
) -> Vec<UsageGroup> {
    let mut buckets = Vec::new();
    if let Some(weekly) = snapshot.seven_day.as_ref() {
        buckets.push(build_claude_bucket(
            "claude-weekly",
            "Weekly Limit Remaining",
            "weekly",
            weekly,
            now,
        ));
    }
    if let Some(five_h) = snapshot.five_hour.as_ref() {
        buckets.push(build_claude_bucket(
            "claude-5h",
            "Five Hour Limit Remaining",
            "5h",
            five_h,
            now,
        ));
    }
    if buckets.is_empty() {
        return Vec::new();
    }

    let group_name = match subscription_type.map(str::trim).filter(|s| !s.is_empty()) {
        Some(sub) => {
            let mut chars = sub.chars();
            let titled = match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => sub.to_string(),
            };
            format!("Claude Code CLI ({titled})")
        }
        None => "Claude Code CLI".to_string(),
    };

    let age = (now.timestamp() - snapshot.captured_at).max(0);
    let description = Some(format!("Last Claude CLI turn · {}", format_age_secs(age)));

    vec![UsageGroup {
        name: group_name,
        description,
        buckets,
    }]
}

async fn fetch_claude_cli_usage_card(
    binary: &str,
    auth_method: &str,
    show_unauthenticated_hint: bool,
    now: DateTime<Utc>,
) -> Option<ProviderQuotaCard> {
    let auth_info =
        match run_cli_output_with_timeout(binary, &["auth", "status"], CLI_PROBE_TIMEOUT).await {
            Ok(o) if o.status.success() => {
                let stdout = String::from_utf8_lossy(&o.stdout);
                parse_claude_auth_status_json(&stdout)
            }
            _ => None,
        };

    if let Some(ref info) = auth_info {
        if !info.logged_in {
            if show_unauthenticated_hint {
                return Some(ProviderQuotaCard {
                    provider: "anthropic".into(),
                    label: "Claude Code CLI".into(),
                    auth_method: auth_method.to_string(),
                    source: "claude_cli".into(),
                    groups: Vec::new(),
                    stats: None,
                    error: Some("Sign in via `claude login` to view Claude Code CLI quota.".into()),
                });
            }
            return None;
        }
    }

    let subscription_type = auth_info
        .as_ref()
        .and_then(|i| i.subscription_type.as_deref());

    let label = match subscription_type {
        Some(sub) => {
            let mut chars = sub.chars();
            let titled = match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => sub.to_string(),
            };
            format!("Claude Code CLI ({titled})")
        }
        None => "Claude Code CLI".to_string(),
    };

    if let Some(snapshot) = load_claude_rate_limit_snapshot() {
        let groups = build_claude_usage_groups(&snapshot, subscription_type, now);
        if !groups.is_empty() {
            return Some(ProviderQuotaCard {
                provider: "anthropic".into(),
                label,
                auth_method: auth_method.to_string(),
                source: "claude_cli".into(),
                groups,
                stats: None,
                error: None,
            });
        }
    }

    if show_unauthenticated_hint || auth_info.as_ref().is_some_and(|i| i.logged_in) {
        Some(ProviderQuotaCard {
            provider: "anthropic".into(),
            label,
            auth_method: auth_method.to_string(),
            source: "claude_cli".into(),
            groups: Vec::new(),
            stats: None,
            error: Some("Send a message with Claude CLI to load quota windows.".into()),
        })
    } else {
        None
    }
}

async fn fetch_codex_cli_usage_card(
    auth_method: &str,
    show_unauthenticated_hint: bool,
    now: DateTime<Utc>,
) -> Option<ProviderQuotaCard> {
    match call_codex_rpc("account/rateLimits/read", serde_json::json!({})).await {
        Ok(payload) => {
            let groups = parse_codex_rate_limits_json(&payload, now);
            if groups.is_empty() {
                if show_unauthenticated_hint {
                    return Some(ProviderQuotaCard {
                        provider: "openai".into(),
                        label: "Codex CLI".into(),
                        auth_method: auth_method.to_string(),
                        source: "codex_app_server".into(),
                        groups: Vec::new(),
                        stats: None,
                        error: Some(
                            "No Codex CLI quota windows available (run `codex login` with a ChatGPT subscription to view limits)."
                                .into(),
                        ),
                    });
                }
                return None;
            }
            Some(ProviderQuotaCard {
                provider: "openai".into(),
                label: "Codex CLI".into(),
                auth_method: auth_method.to_string(),
                source: "codex_app_server".into(),
                groups,
                stats: None,
                error: None,
            })
        }
        Err(CodexRpcError::NotInstalled) => None,
        Err(CodexRpcError::Unauthenticated(_)) => {
            if show_unauthenticated_hint {
                Some(ProviderQuotaCard {
                    provider: "openai".into(),
                    label: "Codex CLI".into(),
                    auth_method: auth_method.to_string(),
                    source: "codex_app_server".into(),
                    groups: Vec::new(),
                    stats: None,
                    error: Some("Sign in via `codex login` to view Codex CLI quota.".into()),
                })
            } else {
                None
            }
        }
        Err(e) => {
            if show_unauthenticated_hint {
                Some(ProviderQuotaCard {
                    provider: "openai".into(),
                    label: "Codex CLI".into(),
                    auth_method: auth_method.to_string(),
                    source: "codex_app_server".into(),
                    groups: Vec::new(),
                    stats: None,
                    error: Some(format!("Failed to query `codex app-server`: {e}")),
                })
            } else {
                None
            }
        }
    }
}

pub(crate) fn parse_codex_rate_limits_json(val: &Value, now: DateTime<Utc>) -> Vec<UsageGroup> {
    let rate_limits = val
        .get("rateLimits")
        .or_else(|| val.get("rate_limits"))
        .filter(|v| v.is_object())
        .or_else(|| {
            val.get("rateLimitsByLimitId")
                .or_else(|| val.get("rate_limits_by_limit_id"))
                .and_then(Value::as_object)
                .and_then(|map| {
                    map.get("codex")
                        .filter(|v| v.is_object())
                        .or_else(|| map.values().find(|v| v.is_object()))
                })
        });

    let Some(rl) = rate_limits else {
        return Vec::new();
    };

    let mut buckets = Vec::new();
    if let Some(secondary) = rl.get("secondary").filter(|w| w.is_object()) {
        buckets.push(parse_codex_window(
            secondary,
            "codex-secondary",
            "Weekly Limit Remaining",
            "weekly",
            now,
        ));
    }
    if let Some(primary) = rl.get("primary").filter(|w| w.is_object()) {
        buckets.push(parse_codex_window(
            primary,
            "codex-primary",
            "Five Hour Limit Remaining",
            "5h",
            now,
        ));
    }

    if buckets.is_empty() {
        return Vec::new();
    }

    let plan_raw = rl
        .get("planType")
        .or_else(|| rl.get("plan_type"))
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
            format!("Codex CLI ({titled})")
        }
        None => "Codex CLI Models".to_string(),
    };

    let credits_note = rl.get("credits").filter(|c| c.is_object()).and_then(|c| {
        if c.get("unlimited").and_then(Value::as_bool) == Some(true) {
            Some("Unlimited credits".to_string())
        } else if c
            .get("hasCredits")
            .or_else(|| c.get("has_credits"))
            .and_then(Value::as_bool)
            == Some(true)
        {
            c.get("balance")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|bal| format!("Credits balance: {bal}"))
        } else {
            None
        }
    });

    let description = match (plan_raw, credits_note) {
        (Some(p), Some(c)) => Some(format!("Codex {p} plan · {c}")),
        (Some(p), None) => Some(format!("Codex {p} plan")),
        (None, Some(c)) => Some(c),
        (None, None) => None,
    };

    vec![UsageGroup {
        name: group_name,
        description,
        buckets,
    }]
}

fn infer_codex_window_label(
    duration_mins: Option<i64>,
    fallback_window: &str,
    fallback_name: &str,
) -> (String, String) {
    let Some(mins) = duration_mins.filter(|&m| m > 0) else {
        return (fallback_window.to_string(), fallback_name.to_string());
    };
    if mins >= 36_000 {
        ("monthly".into(), "Monthly Limit Remaining".into())
    } else if mins >= 7_200 {
        ("weekly".into(), "Weekly Limit Remaining".into())
    } else if mins >= 1_200 {
        ("daily".into(), "Daily Limit Remaining".into())
    } else if mins >= 240 {
        ("5h".into(), "Five Hour Limit Remaining".into())
    } else {
        (fallback_window.to_string(), fallback_name.to_string())
    }
}

fn parse_codex_window(
    win: &Value,
    id: &str,
    default_name: &str,
    default_window: &str,
    now: DateTime<Utc>,
) -> UsageBucket {
    let used_pct = win
        .get("usedPercent")
        .or_else(|| win.get("used_percent"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .clamp(0.0, 100.0);
    let remaining_fraction = (1.0 - used_pct / 100.0).clamp(0.0, 1.0);

    let duration_mins = win
        .get("windowDurationMins")
        .or_else(|| win.get("window_duration_mins"))
        .and_then(Value::as_i64);
    let (window, name) = infer_codex_window_label(duration_mins, default_window, default_name);

    let resets_at = win
        .get("resetsAt")
        .or_else(|| win.get("resets_at"))
        .and_then(Value::as_i64);

    let (reset_time, reset_in_label) = match resets_at {
        Some(ts) if ts > 86_400 => {
            let delta = ts - now.timestamp();
            let iso = DateTime::from_timestamp(ts, 0).map(|dt| dt.to_rfc3339());
            let label = if delta <= 0 {
                Some("Resets soon".to_string())
            } else {
                Some(format_countdown_secs(delta))
            };
            (iso, label)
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

async fn fetch_opencode_usage_card(binary: &str, auth_method: &str) -> ProviderQuotaCard {
    let today_fut = run_cli_output_with_timeout(
        binary,
        &["stats", "--days", "0", "--cost", "--json"],
        CLI_PROBE_TIMEOUT,
    );
    let week_fut = run_cli_output_with_timeout(
        binary,
        &["stats", "--days", "7", "--models", "--cost", "--json"],
        CLI_PROBE_TIMEOUT,
    );
    let (today_res, week_res) = tokio::join!(today_fut, week_fut);

    let week_out = match week_res {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
            return ProviderQuotaCard {
                provider: "opencode".into(),
                label: "OpenCode CLI".into(),
                auth_method: auth_method.to_string(),
                source: "opencode_cli".into(),
                groups: Vec::new(),
                stats: None,
                error: Some(if stderr.is_empty() {
                    format!("`opencode stats --json` exited with {}", o.status)
                } else {
                    stderr
                }),
            };
        }
        Err(e) => {
            return ProviderQuotaCard {
                provider: "opencode".into(),
                label: "OpenCode CLI".into(),
                auth_method: auth_method.to_string(),
                source: "opencode_cli".into(),
                groups: Vec::new(),
                stats: None,
                error: Some(format!("Failed to run `opencode stats --json`: {e}")),
            };
        }
    };

    let today_out = today_res
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();

    match parse_opencode_stats_json(&today_out, &week_out) {
        Ok(stats) => ProviderQuotaCard {
            provider: "opencode".into(),
            label: "OpenCode CLI".into(),
            auth_method: auth_method.to_string(),
            source: "opencode_cli".into(),
            groups: Vec::new(),
            stats: Some(stats),
            error: None,
        },
        Err(err) => ProviderQuotaCard {
            provider: "opencode".into(),
            label: "OpenCode CLI".into(),
            auth_method: auth_method.to_string(),
            source: "opencode_cli".into(),
            groups: Vec::new(),
            stats: None,
            error: Some(err),
        },
    }
}

fn parse_opencode_window_summary(label: &str, val: &Value) -> CliUsageWindowSummary {
    let sessions = val.get("sessions").and_then(Value::as_u64).unwrap_or(0);
    let prompts = val.get("prompts").and_then(Value::as_u64).unwrap_or(0);
    let steps = val.get("steps").and_then(Value::as_u64).unwrap_or(0);
    let tokens = val.get("tokens");
    let input_tokens = tokens
        .and_then(|t| t.get("input"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output_tokens = tokens
        .and_then(|t| t.get("output"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let reasoning_tokens = tokens
        .and_then(|t| t.get("reasoning"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_read_tokens = tokens
        .and_then(|t| t.pointer("/cache/read"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cache_write_tokens = tokens
        .and_then(|t| t.pointer("/cache/write"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_tokens = input_tokens
        .saturating_add(output_tokens)
        .saturating_add(reasoning_tokens)
        .saturating_add(cache_read_tokens)
        .saturating_add(cache_write_tokens);
    let cache_denom = input_tokens.saturating_add(cache_read_tokens);
    let cache_hit_pct = if cache_denom > 0 {
        (cache_read_tokens as f64 / cache_denom as f64) * 100.0
    } else {
        0.0
    };
    let cost_usd = val.get("cost").and_then(Value::as_f64).unwrap_or(0.0);

    CliUsageWindowSummary {
        label: label.to_string(),
        sessions,
        prompts,
        steps,
        input_tokens,
        output_tokens,
        reasoning_tokens,
        cache_read_tokens,
        total_tokens,
        cache_hit_pct,
        cost_usd,
    }
}

pub(crate) fn parse_opencode_stats_json(
    today_raw: &str,
    week_raw: &str,
) -> Result<CliUsageSummary, String> {
    let week_val: Value = serde_json::from_str(week_raw.trim())
        .map_err(|e| format!("Invalid JSON from `opencode stats --days 7 --json`: {e}"))?;
    let today_val: Value = serde_json::from_str(today_raw.trim()).unwrap_or_else(|_| Value::Null);

    let today = parse_opencode_window_summary("Today", &today_val);
    let last_7d = parse_opencode_window_summary("Last 7 Days", &week_val);

    let mut top_models: Vec<CliUsageModelRow> = week_val
        .get("models")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let model_obj = item.get("model");
                    let id = model_obj
                        .and_then(|m| m.get("id"))
                        .and_then(Value::as_str)
                        .or_else(|| item.get("id").and_then(Value::as_str))?
                        .trim();
                    if id.is_empty() {
                        return None;
                    }
                    let provider_id = model_obj
                        .and_then(|m| m.get("providerID"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let model_label = match provider_id {
                        Some(p) if !id.contains('/') => format!("{p}/{id}"),
                        _ => id.to_string(),
                    };
                    let steps = item.get("steps").and_then(Value::as_u64).unwrap_or(0);
                    let tokens = item.get("tokens");
                    let input = tokens
                        .and_then(|t| t.get("input"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let output = tokens
                        .and_then(|t| t.get("output"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let reasoning = tokens
                        .and_then(|t| t.get("reasoning"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cache_read = tokens
                        .and_then(|t| t.pointer("/cache/read"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let cache_write = tokens
                        .and_then(|t| t.pointer("/cache/write"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let total_tokens = input
                        .saturating_add(output)
                        .saturating_add(reasoning)
                        .saturating_add(cache_read)
                        .saturating_add(cache_write);
                    let cache_denom = input.saturating_add(cache_read);
                    let cache_hit_pct = if cache_denom > 0 {
                        (cache_read as f64 / cache_denom as f64) * 100.0
                    } else {
                        0.0
                    };
                    let cost_usd = item.get("cost").and_then(Value::as_f64).unwrap_or(0.0);
                    Some(CliUsageModelRow {
                        model: model_label,
                        steps,
                        total_tokens,
                        cache_hit_pct,
                        cost_usd,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    top_models.sort_by(|a, b| b.total_tokens.cmp(&a.total_tokens));
    top_models.truncate(5);

    Ok(CliUsageSummary {
        today,
        last_7d,
        top_models,
    })
}

/// Renders a clean Markdown + ASCII progress bar report for `/usage` and `mint usage`.
pub fn format_usage_markdown(report: &ProviderUsageReport) -> String {
    if report.providers.is_empty() {
        return "No CLI subscription quota providers detected yet.\n\nInstall `agy` (Antigravity), `codex`, or `opencode` CLI to view live usage, or run `/usage stats [7d|30d|all]` for token & cost analytics.".to_string();
    }

    let mut lines = vec![
        "### Subscription Quota & CLI Usage".to_string(),
        String::new(),
    ];
    for card in &report.providers {
        lines.push(format!("#### {} (`{}`)", card.label, card.source));
        if let Some(err) = &card.error {
            lines.push(format!("⚠️ {err}"));
            lines.push(String::new());
            continue;
        }
        if let Some(stats) = &card.stats {
            for w in [&stats.today, &stats.last_7d] {
                lines.push(format!(
                    "- **{}**: {} tokens · {:.0}% cache hit · ${:.2} · {} sessions ({} prompts)",
                    w.label,
                    format_compact_tokens(w.total_tokens),
                    w.cache_hit_pct,
                    w.cost_usd,
                    w.sessions,
                    w.prompts,
                ));
            }
            if !stats.top_models.is_empty() {
                lines.push(String::new());
                lines.push("**Models (7d)**".to_string());
                for m in &stats.top_models {
                    let cost_label = if m.cost_usd == 0.0 {
                        "Free".to_string()
                    } else {
                        format!("${:.2}", m.cost_usd)
                    };
                    lines.push(format!(
                        "- `{}`: {} tokens · {:.0}% cache · {} steps · {}",
                        m.model,
                        format_compact_tokens(m.total_tokens),
                        m.cache_hit_pct,
                        m.steps,
                        cost_label,
                    ));
                }
            }
            lines.push(String::new());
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
            by_model: Vec::new(),
            daily: Vec::new(),
            first_recorded_at: None,
            generated_at: chrono::Local::now().timestamp(),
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
    fn parses_codex_app_server_rate_limits_json() {
        let now = DateTime::parse_from_rfc3339("2026-12-04T08:30:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let primary_reset = now.timestamp() + 14_460;
        let secondary_reset = now.timestamp() + 338_400;

        let payload = serde_json::json!({
            "ordinaryUsageAllowed": true,
            "rateLimits": {
                "limitId": "codex",
                "primary": {
                    "usedPercent": 31,
                    "windowDurationMins": 300,
                    "resetsAt": primary_reset
                },
                "secondary": {
                    "usedPercent": 12,
                    "windowDurationMins": 10080,
                    "resetsAt": secondary_reset
                },
                "credits": {
                    "hasCredits": true,
                    "unlimited": false,
                    "balance": "$15.00"
                },
                "planType": "plus"
            }
        });

        let groups = parse_codex_rate_limits_json(&payload, now);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Codex CLI (Plus)");
        assert_eq!(
            groups[0].description.as_deref(),
            Some("Codex plus plan · Credits balance: $15.00")
        );
        assert_eq!(groups[0].buckets.len(), 2);
        assert_eq!(groups[0].buckets[0].name, "Weekly Limit Remaining");
        assert!((groups[0].buckets[0].remaining_fraction - 0.88).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[0].reset_in_label.as_deref(),
            Some("Resets in 3d 22h")
        );
        assert_eq!(groups[0].buckets[1].name, "Five Hour Limit Remaining");
        assert!((groups[0].buckets[1].remaining_fraction - 0.69).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[1].reset_in_label.as_deref(),
            Some("Resets in 4h 1m")
        );

        // Fallback via `rateLimitsByLimitId` when top-level `rateLimits` is absent
        let map_payload = serde_json::json!({
            "rateLimitsByLimitId": {
                "codex": {
                    "primary": {
                        "usedPercent": 0,
                        "windowDurationMins": 43200,
                        "resetsAt": now.timestamp() + 3600
                    },
                    "planType": "free"
                }
            }
        });
        let map_groups = parse_codex_rate_limits_json(&map_payload, now);
        assert_eq!(map_groups[0].name, "Codex CLI (Free)");
        assert_eq!(map_groups[0].buckets[0].window, "monthly");
        assert_eq!(map_groups[0].buckets[0].name, "Monthly Limit Remaining");
    }

    #[test]
    fn handles_empty_or_null_codex_rate_limits_gracefully() {
        let now = Utc::now();
        let empty = serde_json::json!({ "rateLimits": null });
        assert!(parse_codex_rate_limits_json(&empty, now).is_empty());
        let no_windows = serde_json::json!({ "rateLimits": { "planType": "plus" } });
        assert!(parse_codex_rate_limits_json(&no_windows, now).is_empty());
    }

    #[test]
    fn formats_reset_countdown_cleanly() {
        assert_eq!(format_countdown_secs(30), "Resets in < 1m");
        assert_eq!(format_countdown_secs(1800), "Resets in 30m");
        assert_eq!(format_countdown_secs(14460), "Resets in 4h 1m");
        assert_eq!(format_countdown_secs(338400), "Resets in 3d 22h");
    }

    #[test]
    fn usage_cache_invalidates_when_auth_method_changes() {
        let mut api_cfg = MintConfig::default();
        api_cfg.openai_auth_method = "api_key".into();
        let mut cli_cfg = MintConfig::default();
        cli_cfg.openai_auth_method = "cli".into();

        let api_key = usage_cache_key(&api_cfg);
        let cli_key = usage_cache_key(&cli_cfg);
        let sample = ProviderUsageReport {
            providers: Vec::new(),
            fetched_at: 123,
        };
        let cache = Mutex::new(Some((Instant::now(), api_key.clone(), sample.clone())));

        assert_eq!(read_cached_usage(&cache, &api_key), Some(sample));
        assert_eq!(read_cached_usage(&cache, &cli_key), None);
    }

    #[test]
    fn parses_opencode_stats_json_with_today_7d_cache_and_models() {
        let today = r#"{"sessions":3,"prompts":5,"steps":11,"tokens":{"input":10000,"output":2000,"reasoning":500,"cache":{"read":90000,"write":0}},"cost":0}"#;
        let week = r#"{
            "sessions": 180,
            "prompts": 208,
            "steps": 1077,
            "tokens": {"input": 7064207, "output": 306269, "reasoning": 534671, "cache": {"read": 95564416, "write": 0}},
            "cost": 0,
            "models": [
                {"model": {"id": "deepseek-v4.1-flash-free", "providerID": "opencode"}, "steps": 500, "tokens": {"input": 1570988, "output": 161157, "reasoning": 270928, "cache": {"read": 35760640, "write": 0}}, "cost": 0},
                {"model": {"id": "subq-savant-1.4-free", "providerID": "opencode"}, "steps": 577, "tokens": {"input": 5493219, "output": 145112, "reasoning": 263743, "cache": {"read": 59803776, "write": 0}}, "cost": 0}
            ]
        }"#;
        let parsed = parse_opencode_stats_json(today, week).unwrap();
        assert_eq!(parsed.today.sessions, 3);
        assert_eq!(parsed.today.total_tokens, 102_500);
        assert!((parsed.today.cache_hit_pct - 90.0).abs() < 0.1);
        assert_eq!(parsed.last_7d.sessions, 180);
        assert_eq!(parsed.top_models.len(), 2);
        // Sorted by total_tokens descending
        assert_eq!(parsed.top_models[0].model, "opencode/subq-savant-1.4-free");
        assert_eq!(
            parsed.top_models[1].model,
            "opencode/deepseek-v4.1-flash-free"
        );
    }

    #[test]
    fn parses_claude_rate_limit_event_and_builds_usage_groups() {
        let now = DateTime::parse_from_rfc3339("2026-12-23T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let event = serde_json::json!({
            "type": "rate_limit_event",
            "rate_limit_info": {
                "status": "allowed",
                "resetsAt": now.timestamp() + 3_600,
                "rateLimitType": "five_hour",
                "unifiedWindows": {
                    "five_hour": {
                        "utilization": 0.03,
                        "resetsAt": now.timestamp() + 3_600,
                        "status": "allowed"
                    },
                    "seven_day": {
                        "utilization": 0.25,
                        "resetsAt": now.timestamp() + 2 * 86_400 + 3 * 3_600,
                        "status": "allowed"
                    }
                }
            }
        });
        let snap = parse_claude_rate_limit_event(&event, now.timestamp() - 120).unwrap();
        let groups = build_claude_usage_groups(&snap, Some("team"), now);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Claude Code CLI (Team)");
        assert_eq!(
            groups[0].description.as_deref(),
            Some("Last Claude CLI turn · 2m ago")
        );
        assert_eq!(groups[0].buckets.len(), 2);
        assert_eq!(groups[0].buckets[0].name, "Weekly Limit Remaining");
        assert!((groups[0].buckets[0].remaining_fraction - 0.75).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[0].reset_in_label.as_deref(),
            Some("Resets in 2d 3h")
        );
        assert_eq!(groups[0].buckets[1].name, "Five Hour Limit Remaining");
        assert!((groups[0].buckets[1].remaining_fraction - 0.97).abs() < 1e-6);
        assert_eq!(
            groups[0].buckets[1].reset_in_label.as_deref(),
            Some("Resets in 1h 0m")
        );

        // Expired window resets back to 100% remaining instead of showing stale utilization
        let later = now + chrono::Duration::hours(2);
        let groups_after_reset = build_claude_usage_groups(&snap, Some("team"), later);
        assert!((groups_after_reset[0].buckets[1].remaining_fraction - 1.0).abs() < 1e-6);
        assert_eq!(
            groups_after_reset[0].buckets[1].reset_in_label.as_deref(),
            Some("Window reset")
        );

        // Auth status JSON parsing
        let auth = parse_claude_auth_status_json(
            r#"{"loggedIn":true,"subscriptionType":"team","planTier":"other"}"#,
        )
        .unwrap();
        assert!(auth.logged_in);
        assert_eq!(auth.subscription_type.as_deref(), Some("team"));
    }
}
