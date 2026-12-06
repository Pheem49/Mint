//! Persistent per-turn token & estimated-cost ledger backed by SQLite (`usage_events`).
//!
//! Records every completed chat turn (API Key, OAuth Subscription, CLI Bridge, and Local)
//! and aggregates daily stacked charts, per-provider shares, and token totals for the
//! Usage Analytics Dashboard (`/usage stats`, `mint usage --stats`, Desktop & Web UI).

use std::collections::BTreeMap;

use chrono::{Duration, Local, NaiveDate, TimeZone};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::{MemoryError, MemoryStore};

/// Input payload for recording a single completed model turn.
#[derive(Debug, Clone)]
pub struct UsageEventInput {
    pub chat_id: Option<String>,
    pub provider: String,
    pub model: String,
    pub auth_method: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub thinking_tokens: u64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub thinking_tokens: u64,
    pub total_tokens: u64,
    pub uncached_tokens: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsageBreakdown {
    pub provider: String,
    pub label: String,
    pub cost_usd: f64,
    pub cost_share_pct: f64,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub turns: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct DailyProviderSlice {
    pub cost_usd: f64,
    pub total_tokens: u64,
    pub turns: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DailyUsageBucket {
    /// Local date string `YYYY-MM-DD`.
    pub date_key: String,
    pub total_cost_usd: f64,
    pub total_tokens: u64,
    pub by_provider: BTreeMap<String, DailyProviderSlice>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsageBreakdown {
    pub provider: String,
    pub model: String,
    pub cost_usd: f64,
    pub cost_share_pct: f64,
    pub total_tokens: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens: u64,
    pub thinking_tokens: u64,
    pub turns: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageAnalyticsReport {
    /// Window length in days (`7`, `30`, `90`, or `0` for all time).
    pub days: u32,
    pub total_cost_usd: f64,
    pub total_sessions: u64,
    pub total_turns: u64,
    pub totals: UsageTotals,
    pub by_provider: Vec<ProviderUsageBreakdown>,
    #[serde(default)]
    pub by_model: Vec<ModelUsageBreakdown>,
    pub daily: Vec<DailyUsageBucket>,
    /// Earliest recorded event timestamp (unix seconds) in `usage_events`.
    #[serde(default)]
    pub first_recorded_at: Option<i64>,
    /// Timestamp (unix seconds) when this report was computed.
    #[serde(default)]
    pub generated_at: i64,
}

/// Estimates equivalent public API cost in USD for a single turn.
/// Local providers (`ollama`, `local_openai`) always return `0.0`.
pub fn estimate_cost_usd(
    provider: &str,
    model: &str,
    input_tokens: u64,
    output_tokens: u64,
    cached_tokens: u64,
) -> f64 {
    let p = provider.trim().to_ascii_lowercase();
    let m = model.trim().to_ascii_lowercase();
    if p == "ollama" || p == "local_openai" {
        return 0.0;
    }

    // Approximate USD per 1M tokens: (input_per_m, output_per_m, cached_input_per_m)
    let (in_rate, out_rate, cache_rate) = if m.contains("opus") {
        (15.0, 75.0, 1.5)
    } else if m.contains("sonnet") {
        (3.0, 15.0, 0.3)
    } else if m.contains("haiku") {
        (0.8, 4.0, 0.08)
    } else if m.contains("deepseek") {
        (0.27, 1.10, 0.07)
    } else if m.contains("gemini-4-neon") || m.contains("pro") || m.contains("orchestrator") {
        (1.25, 10.0, 0.31)
    } else if m.contains("gemini") {
        (0.30, 2.50, 0.075)
    } else if m.contains("codex") || m.contains("gpt-5") || m.contains("o3") || m.contains("o4") {
        (2.0, 8.0, 0.50)
    } else if m.contains("gpt-4o-mini") {
        (0.15, 0.60, 0.075)
    } else if m.contains("gpt-4") {
        (2.50, 10.0, 1.25)
    } else if p == "anthropic" {
        (3.0, 15.0, 0.3)
    } else if p == "openai" {
        (2.0, 8.0, 0.5)
    } else if p == "gemini" {
        (0.30, 2.50, 0.075)
    } else if p == "deepseek" {
        (0.27, 1.10, 0.07)
    } else {
        (1.0, 4.0, 0.25)
    };

    let uncached_in = input_tokens.saturating_sub(cached_tokens) as f64;
    let cached_in = cached_tokens as f64;
    let out = output_tokens as f64;

    let usd = (uncached_in * in_rate + cached_in * cache_rate + out * out_rate) / 1_000_000.0;
    (usd * 100_000.0).round() / 100_000.0
}

fn canonical_provider_label(provider: &str) -> String {
    match provider.trim().to_ascii_lowercase().as_str() {
        "gemini" => "Gemini".into(),
        "openai" => "ChatGPT / OpenAI".into(),
        "anthropic" => "Claude".into(),
        "deepseek" => "DeepSeek".into(),
        "openrouter" => "OpenRouter".into(),
        "ollama" => "Ollama".into(),
        "local_openai" => "Local OpenAI".into(),
        "huggingface" => "Hugging Face".into(),
        other => other.strip_prefix("custom:").unwrap_or(other).to_string(),
    }
}

impl MemoryStore {
    /// Persists a single completed turn's token & cost telemetry into `usage_events`.
    pub fn record_usage_event(&self, event: &UsageEventInput) -> Result<(), MemoryError> {
        let now = Local::now();
        let created_at = now.timestamp();
        let date_key = now.format("%Y-%m-%d").to_string();
        self.record_usage_event_at(event, created_at, &date_key)
    }

    pub(crate) fn record_usage_event_at(
        &self,
        event: &UsageEventInput,
        created_at: i64,
        date_key: &str,
    ) -> Result<(), MemoryError> {
        let conn = self.connection()?;
        conn.execute(
            "INSERT INTO usage_events (
                created_at, date_key, chat_id, provider, model, auth_method,
                input_tokens, output_tokens, cached_tokens, thinking_tokens, estimated_cost_usd
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                created_at,
                date_key,
                event.chat_id.as_deref(),
                event.provider,
                event.model,
                event.auth_method,
                event.input_tokens as i64,
                event.output_tokens as i64,
                event.cached_tokens as i64,
                event.thinking_tokens as i64,
                event.estimated_cost_usd,
            ],
        )?;
        Ok(())
    }

    /// Aggregates usage analytics over the last `days` (`0` = all time), optionally
    /// filtered to a single `provider_filter`.
    pub fn query_usage_analytics(
        &self,
        days: u32,
        provider_filter: Option<&str>,
    ) -> Result<UsageAnalyticsReport, MemoryError> {
        let today = Local::now().date_naive();
        self.query_usage_analytics_as_of(days, provider_filter, today)
    }

    pub(crate) fn query_usage_analytics_as_of(
        &self,
        days: u32,
        provider_filter: Option<&str>,
        today: NaiveDate,
    ) -> Result<UsageAnalyticsReport, MemoryError> {
        let conn = self.connection()?;
        let normalized_filter = provider_filter
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));

        let cutoff_ts: i64 = if days == 0 {
            0
        } else {
            let start_date = today - Duration::days(i64::from(days.saturating_sub(1)));
            let start_dt = start_date
                .and_hms_opt(0, 0, 0)
                .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
                .map(|dt| dt.timestamp())
                .unwrap_or(0);
            start_dt
        };

        // 1. Totals + distinct sessions
        let (
            total_turns,
            total_sessions,
            sum_in,
            sum_out,
            sum_cached,
            sum_thinking,
            total_cost_usd,
        ): (i64, i64, i64, i64, i64, i64, f64) = if let Some(pf) = normalized_filter {
            conn.query_row(
                "SELECT
                    COUNT(*),
                    COUNT(DISTINCT COALESCE(chat_id, 'default')),
                    COALESCE(SUM(input_tokens), 0),
                    COALESCE(SUM(output_tokens), 0),
                    COALESCE(SUM(cached_tokens), 0),
                    COALESCE(SUM(thinking_tokens), 0),
                    COALESCE(SUM(estimated_cost_usd), 0.0)
                 FROM usage_events
                 WHERE created_at >= ?1 AND provider = ?2",
                params![cutoff_ts, pf],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )?
        } else {
            conn.query_row(
                "SELECT
                    COUNT(*),
                    COUNT(DISTINCT COALESCE(chat_id, 'default')),
                    COALESCE(SUM(input_tokens), 0),
                    COALESCE(SUM(output_tokens), 0),
                    COALESCE(SUM(cached_tokens), 0),
                    COALESCE(SUM(thinking_tokens), 0),
                    COALESCE(SUM(estimated_cost_usd), 0.0)
                 FROM usage_events
                 WHERE created_at >= ?1",
                params![cutoff_ts],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )?
        };

        let in_u = sum_in.max(0) as u64;
        let out_u = sum_out.max(0) as u64;
        let cached_u = sum_cached.max(0) as u64;
        let thinking_u = sum_thinking.max(0) as u64;
        let total_tokens = in_u.saturating_add(out_u);
        let uncached_tokens = total_tokens.saturating_sub(cached_u);

        // 2. Per-provider breakdown
        let mut by_provider = Vec::new();
        {
            let sql = if normalized_filter.is_some() {
                "SELECT provider, COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), COALESCE(SUM(estimated_cost_usd), 0.0)
                 FROM usage_events
                 WHERE created_at >= ?1 AND provider = ?2
                 GROUP BY provider
                 ORDER BY SUM(estimated_cost_usd) DESC, SUM(input_tokens + output_tokens) DESC"
            } else {
                "SELECT provider, COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), COALESCE(SUM(estimated_cost_usd), 0.0)
                 FROM usage_events
                 WHERE created_at >= ?1
                 GROUP BY provider
                 ORDER BY SUM(estimated_cost_usd) DESC, SUM(input_tokens + output_tokens) DESC"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = if let Some(pf) = normalized_filter {
                stmt.query_map(params![cutoff_ts, pf], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, f64>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
            } else {
                stmt.query_map(params![cutoff_ts], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, f64>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
            };

            for (prov, turns, pin, pout, cost) in rows {
                let pin_u = pin.max(0) as u64;
                let pout_u = pout.max(0) as u64;
                let ptotal = pin_u.saturating_add(pout_u);
                let share = if total_cost_usd > 0.0 {
                    (cost / total_cost_usd) * 100.0
                } else if total_tokens > 0 {
                    (ptotal as f64 / total_tokens as f64) * 100.0
                } else {
                    0.0
                };
                by_provider.push(ProviderUsageBreakdown {
                    label: canonical_provider_label(&prov),
                    provider: prov,
                    cost_usd: cost,
                    cost_share_pct: (share * 10.0).round() / 10.0,
                    total_tokens: ptotal,
                    input_tokens: pin_u,
                    output_tokens: pout_u,
                    turns: turns.max(0) as u64,
                });
            }
        }

        // 3. Daily stacked buckets (gap-filled across the requested window)
        let mut daily_map: BTreeMap<String, DailyUsageBucket> = BTreeMap::new();
        if days > 0 {
            for offset in (0..days).rev() {
                let d = today - Duration::days(i64::from(offset));
                let key = d.format("%Y-%m-%d").to_string();
                daily_map.insert(
                    key.clone(),
                    DailyUsageBucket {
                        date_key: key,
                        total_cost_usd: 0.0,
                        total_tokens: 0,
                        by_provider: BTreeMap::new(),
                    },
                );
            }
        }

        {
            let sql = if normalized_filter.is_some() {
                "SELECT date_key, provider, COUNT(*), COALESCE(SUM(input_tokens + output_tokens), 0), COALESCE(SUM(estimated_cost_usd), 0.0)
                 FROM usage_events
                 WHERE created_at >= ?1 AND provider = ?2
                 GROUP BY date_key, provider
                 ORDER BY date_key ASC"
            } else {
                "SELECT date_key, provider, COUNT(*), COALESCE(SUM(input_tokens + output_tokens), 0), COALESCE(SUM(estimated_cost_usd), 0.0)
                 FROM usage_events
                 WHERE created_at >= ?1
                 GROUP BY date_key, provider
                 ORDER BY date_key ASC"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = if let Some(pf) = normalized_filter {
                stmt.query_map(params![cutoff_ts, pf], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, f64>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
            } else {
                stmt.query_map(params![cutoff_ts], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, f64>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
            };

            for (date_key, prov, turns, tokens, cost) in rows {
                let tokens_u = tokens.max(0) as u64;
                let bucket =
                    daily_map
                        .entry(date_key.clone())
                        .or_insert_with(|| DailyUsageBucket {
                            date_key,
                            total_cost_usd: 0.0,
                            total_tokens: 0,
                            by_provider: BTreeMap::new(),
                        });
                bucket.total_cost_usd += cost;
                bucket.total_tokens = bucket.total_tokens.saturating_add(tokens_u);
                bucket.by_provider.insert(
                    prov,
                    DailyProviderSlice {
                        cost_usd: cost,
                        total_tokens: tokens_u,
                        turns: turns.max(0) as u64,
                    },
                );
            }
        }

        // 2b. Per-model breakdown
        let mut by_model = Vec::new();
        {
            let sql = if normalized_filter.is_some() {
                "SELECT provider, model, COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), COALESCE(SUM(cached_tokens), 0), COALESCE(SUM(thinking_tokens), 0), COALESCE(SUM(estimated_cost_usd), 0.0)
                 FROM usage_events
                 WHERE created_at >= ?1 AND provider = ?2
                 GROUP BY provider, model
                 ORDER BY SUM(estimated_cost_usd) DESC, SUM(input_tokens + output_tokens) DESC"
            } else {
                "SELECT provider, model, COUNT(*), COALESCE(SUM(input_tokens), 0), COALESCE(SUM(output_tokens), 0), COALESCE(SUM(cached_tokens), 0), COALESCE(SUM(thinking_tokens), 0), COALESCE(SUM(estimated_cost_usd), 0.0)
                 FROM usage_events
                 WHERE created_at >= ?1
                 GROUP BY provider, model
                 ORDER BY SUM(estimated_cost_usd) DESC, SUM(input_tokens + output_tokens) DESC"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = if let Some(pf) = normalized_filter {
                stmt.query_map(params![cutoff_ts, pf], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, f64>(7)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
            } else {
                stmt.query_map(params![cutoff_ts], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, f64>(7)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?
            };

            for (prov, model_name, turns, p_in, p_out, p_cached, p_thinking, p_cost) in rows {
                let p_in_u = p_in.max(0) as u64;
                let p_out_u = p_out.max(0) as u64;
                let p_total = p_in_u.saturating_add(p_out_u);
                let share = if total_cost_usd > 0.0 {
                    (p_cost / total_cost_usd) * 100.0
                } else if total_tokens > 0 {
                    (p_total as f64 / total_tokens as f64) * 100.0
                } else {
                    0.0
                };
                by_model.push(ModelUsageBreakdown {
                    provider: prov,
                    model: model_name,
                    cost_usd: p_cost,
                    cost_share_pct: (share * 10.0).round() / 10.0,
                    total_tokens: p_total,
                    input_tokens: p_in_u,
                    output_tokens: p_out_u,
                    cached_tokens: p_cached.max(0) as u64,
                    thinking_tokens: p_thinking.max(0) as u64,
                    turns: turns.max(0) as u64,
                });
            }
        }

        let first_recorded_at: Option<i64> = if let Some(pf) = normalized_filter {
            conn.query_row(
                "SELECT MIN(created_at) FROM usage_events WHERE provider = ?1",
                params![pf],
                |r| r.get(0),
            )
            .ok()
            .flatten()
        } else {
            conn.query_row("SELECT MIN(created_at) FROM usage_events", [], |r| r.get(0))
                .ok()
                .flatten()
        };

        Ok(UsageAnalyticsReport {
            days,
            total_cost_usd,
            total_sessions: total_sessions.max(0) as u64,
            total_turns: total_turns.max(0) as u64,
            totals: UsageTotals {
                input_tokens: in_u,
                output_tokens: out_u,
                cached_tokens: cached_u,
                thinking_tokens: thinking_u,
                total_tokens,
                uncached_tokens,
            },
            by_provider,
            by_model,
            daily: daily_map.into_values().collect(),
            first_recorded_at,
            generated_at: Local::now().timestamp(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_cost_usd_handles_cloud_and_local_models() {
        let local = estimate_cost_usd("ollama", "llama3:latest", 50_000, 10_000, 0);
        assert_eq!(local, 0.0);

        let gemini = estimate_cost_usd("gemini", "gemini-4-hydrogen-low", 1_000_000, 1_000_000, 0);
        assert!((gemini - 2.80).abs() < 1e-4);

        let codex = estimate_cost_usd("openai", "gpt-5.3-codex", 1_000_000, 500_000, 0);
        assert!((codex - 6.0).abs() < 1e-4);
    }

    #[test]
    fn records_and_aggregates_usage_events_with_gap_filling() {
        let dir = std::env::temp_dir().join(format!("mint_usage_test_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = MemoryStore::open(dir.join("memory.sqlite"));

        let today = NaiveDate::from_ymd_opt(2026, 12, 4).unwrap();
        let today_ts = today
            .and_hms_opt(12, 0, 0)
            .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
            .unwrap()
            .timestamp();
        let two_days_ago = today - Duration::days(2);
        let two_days_ago_ts = two_days_ago
            .and_hms_opt(12, 0, 0)
            .and_then(|ndt| Local.from_local_datetime(&ndt).earliest())
            .unwrap()
            .timestamp();

        store
            .record_usage_event_at(
                &UsageEventInput {
                    chat_id: Some("chat-1".into()),
                    provider: "gemini".into(),
                    model: "gemini-4-hydrogen-medium".into(),
                    auth_method: "cli".into(),
                    input_tokens: 100_000,
                    output_tokens: 20_000,
                    cached_tokens: 10_000,
                    thinking_tokens: 500,
                    estimated_cost_usd: 1.50,
                },
                today_ts,
                "2026-12-04",
            )
            .unwrap();

        store
            .record_usage_event_at(
                &UsageEventInput {
                    chat_id: Some("chat-2".into()),
                    provider: "openai".into(),
                    model: "gpt-5.3-codex".into(),
                    auth_method: "oauth".into(),
                    input_tokens: 50_000,
                    output_tokens: 10_000,
                    cached_tokens: 0,
                    thinking_tokens: 0,
                    estimated_cost_usd: 0.50,
                },
                two_days_ago_ts,
                "2026-12-02",
            )
            .unwrap();

        let report = store.query_usage_analytics_as_of(7, None, today).unwrap();
        assert_eq!(report.days, 7);
        assert_eq!(report.daily.len(), 7);
        assert_eq!(report.total_turns, 2);
        assert_eq!(report.total_sessions, 2);
        assert!((report.total_cost_usd - 2.00).abs() < 1e-6);
        assert_eq!(report.totals.total_tokens, 180_000);
        assert_eq!(report.totals.thinking_tokens, 500);
        assert_eq!(report.by_provider.len(), 2);
        assert_eq!(report.by_provider[0].provider, "gemini");
        assert!((report.by_provider[0].cost_share_pct - 75.0).abs() < 1e-6);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
