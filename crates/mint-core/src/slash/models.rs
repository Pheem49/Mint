//! Provider → model presets, shared by the slash engine's `/models` picker, the
//! CLI onboarding wizard (`crates/mint-cli/src/onboard.rs`), and the CLI's
//! `model_options_for_provider` (`crates/mint-cli/src/interactive/confirm.rs`).
//!
//! For live model lists prefer [`model_options_for_provider_async`], which tries
//! the provider's API first and falls back to the static presets here.

use crate::MintConfig;

pub const GEMINI_MODEL_PRESETS: &[&str] = &[
    "gemini-3.6-flash",
    "gemini-3.5-flash",
    "gemini-3.5-flash-lite",
    "gemini-3.1-flash-lite",
    "gemini-2.5-flash",
];

pub const ANTHROPIC_MODEL_PRESETS: &[&str] = &[
    "claude-sonnet-5",
    "claude-opus-5",
    "claude-sonnet-4.6",
    "claude-opus-4.8",
    "claude-haiku-4.5",
];

pub const OPENAI_MODEL_PRESETS: &[&str] = &[
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
    "gpt-5.5-thinking",
    "gpt-5.5-pro",
];

/// Fallback models supported by OpenAI's ChatGPT Subscription / Codex OAuth backend
/// (`chatgpt.com/backend-api/codex/responses`) and `codex` CLI when live discovery
/// via `chatgpt.com/backend-api/codex/models` is unavailable.
pub const OPENAI_CODEX_OAUTH_MODELS: &[&str] = &[
    "gpt-6-luna",
    "gpt-5.6-luna",
    "gpt-5.3-codex",
    "gpt-5.2-codex",
    "gpt-5.1-codex-max",
    "gpt-5.1-codex-mini",
];

/// Models supported by Anthropic's Claude Code CLI (`claude -p --model ...`).
pub const CLAUDE_CLI_MODELS: &[&str] =
    &["claude-sonnet-4-6", "claude-opus-4-6", "claude-haiku-4-5"];

pub const OPENROUTER_MODEL_PRESETS: &[&str] = &[
    "openai/gpt-5.6-terra",
    "anthropic/claude-sonnet-5",
    "google/gemini-3.6-flash",
    "x-ai/grok-4.5",
    "deepseek/deepseek-v4-pro",
];

pub const OPENROUTER_POPULAR_MODELS: &[&str] = &[
    "anthropic/claude-3.7-sonnet",
    "anthropic/claude-3.5-sonnet",
    "openai/gpt-4o",
    "openai/gpt-4o-mini",
    "deepseek/deepseek-r1",
    "deepseek/deepseek-chat",
    "google/gemini-2.5-flash",
    "google/gemini-2.5-pro",
    "meta-llama/llama-3.3-70b-instruct",
    "qwen/qwen-2.5-72b-instruct",
];

pub fn is_free_model(model_id: &str) -> bool {
    let lower = model_id.to_ascii_lowercase();
    lower.ends_with(":free") || lower.contains(":free")
}

pub fn popular_models_for_provider(provider: &str) -> &'static [&'static str] {
    match provider {
        "openrouter" => OPENROUTER_POPULAR_MODELS,
        "gemini" => GEMINI_MODEL_PRESETS,
        "anthropic" => ANTHROPIC_MODEL_PRESETS,
        "openai" => OPENAI_MODEL_PRESETS,
        "deepseek" => DEEPSEEK_MODEL_PRESETS,
        "huggingface" => HUGGINGFACE_MODEL_PRESETS,
        _ => &[],
    }
}

pub const DEEPSEEK_MODEL_PRESETS: &[&str] = &[
    "deepseek-flash",
    "deepseek-v4-pro",
    "deepseek-chat",
    "deepseek-reasoner",
];

pub const HUGGINGFACE_MODEL_PRESETS: &[&str] = &[
    "Qwen/Qwen3.6-27B",
    "deepseek-ai/DeepSeek-V4-Flash",
    "google/gemma-3-27b-it",
    "meta-llama/Llama-3.3-70B-Instruct",
    "microsoft/phi-4",
    "zai-org/GLM-5.2-FP8",
    "mistralai/Mistral-Large-Instruct",
    "openai/gpt-oss-120b",
];

/// Locally installed Ollama models, from `ollama list`. Empty when Ollama isn't
/// installed or running.
pub fn installed_ollama_models() -> Vec<String> {
    let output = match std::process::Command::new("ollama").arg("list").output() {
        Ok(output) if output.status.success() => output,
        _ => return Vec::new(),
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| !name.trim().is_empty())
        .map(|name| name.to_string())
        .collect()
}

/// Human-facing provider name, matching the frontend's `providerLabel()`
/// (`src/renderer/shared/utils/providers.ts`) so the `/models` confirmation and
/// the `provider_change` chip read the same on every surface.
pub fn provider_display_name(config: &MintConfig, provider: &str) -> String {
    match provider {
        "gemini" => "Gemini".into(),
        "openai" => "OpenAI".into(),
        "openrouter" => "OpenRouter".into(),
        "deepseek" => "DeepSeek".into(),
        "anthropic" => "Claude".into(),
        "huggingface" => "Hugging Face".into(),
        "local_openai" => "Local OpenAI".into(),
        "ollama" => "Ollama".into(),
        p if p.starts_with("custom:") => config
            .resolve_custom_provider(p)
            .map(|cp| cp.display_name.clone())
            .unwrap_or_else(|| p.to_string()),
        other => other.to_string(),
    }
}

/// Suggested model ids for `provider`. Static presets for the hosted providers,
/// a live `ollama list` for `ollama`, and the configured model ids for a
/// `custom:<id>` provider. Empty when nothing is known.
pub fn model_options_for_provider(config: &MintConfig, provider: &str) -> Vec<String> {
    match provider {
        "gemini" => GEMINI_MODEL_PRESETS,
        "anthropic" => ANTHROPIC_MODEL_PRESETS,
        "openai" => OPENAI_MODEL_PRESETS,
        "openrouter" => OPENROUTER_MODEL_PRESETS,
        "deepseek" => DEEPSEEK_MODEL_PRESETS,
        "huggingface" => HUGGINGFACE_MODEL_PRESETS,
        "ollama" => return installed_ollama_models(),
        p if p.starts_with("custom:") => {
            return config
                .resolve_custom_provider(p)
                .map(|cp| cp.models.iter().map(|m| m.model_id.clone()).collect())
                .unwrap_or_default();
        }
        _ => &[],
    }
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// Like [`model_options_for_provider`] but tries the provider's live API first.
///
/// On success the live list replaces the static presets for this call; on any
/// network/auth error it silently falls back to the static presets, so callers
/// always get *something* useful even when offline or before the user has
/// entered an API key.
///
/// Results are cached for 1 hour inside [`super::model_fetcher`].
pub async fn model_options_for_provider_async(config: &MintConfig, provider: &str) -> Vec<String> {
    // Resolve the API key and optional base URL for this provider.
    let (api_key, base_url): (&str, Option<&str>) = match provider {
        "gemini" => (&config.api_key, None),
        "anthropic" => (&config.anthropic_api_key, None),
        "openai" => (&config.openai_api_key, None),
        "openrouter" => (&config.openrouter_api_key, None),
        "deepseek" => (&config.deepseek_api_key, None),
        "local_openai" => ("", Some(config.local_api_base_url.as_str())),
        // Ollama and HuggingFace keep their existing sync paths.
        _ => return model_options_for_provider(config, provider),
    };

    model_options_for_provider_with_credentials_async(config, provider, api_key, base_url).await
}

/// Fetch using credentials supplied by a UI form, then apply the same preset
/// fallback policy used by the CLI picker.
pub async fn model_options_for_provider_with_credentials_async(
    config: &MintConfig,
    provider: &str,
    api_key: &str,
    base_url: Option<&str>,
) -> Vec<String> {
    model_options_for_provider_with_auth_async(config, provider, api_key, base_url, None).await
}

/// Auth-method-aware model resolver shared by TUI `/models`, Desktop IPC, and Web API.
///
/// When `provider` is using OAuth or CLI-bridge authentication (either saved in `config`
/// or supplied as an unsaved `auth_method_override` from the Settings UI), returns the
/// models actually supported by that subscription / CLI instead of the API-key catalog.
pub async fn model_options_for_provider_with_auth_async(
    config: &MintConfig,
    provider: &str,
    api_key: &str,
    base_url: Option<&str>,
    auth_method_override: Option<&str>,
) -> Vec<String> {
    use crate::provider_auth::{
        ProviderAuthMethod, auth_method_for_provider, resolve_installed_cli_binary,
    };

    let method = auth_method_override
        .filter(|s| !s.trim().is_empty())
        .map(ProviderAuthMethod::parse)
        .unwrap_or_else(|| auth_method_for_provider(config, provider));

    match (provider, method) {
        ("gemini", ProviderAuthMethod::OAuth) => {
            let live_gemini = super::model_fetcher::fetch_gemini_models_oauth().await;
            if !live_gemini.is_empty() {
                return live_gemini;
            }
            return GEMINI_MODEL_PRESETS.iter().map(|s| s.to_string()).collect();
        }
        ("gemini", ProviderAuthMethod::Cli) => {
            if resolve_installed_cli_binary("gemini").map(|(bin, _)| bin) == Some("agy") {
                let agy_models = fetch_agy_models_cached().await;
                if !agy_models.is_empty() {
                    return agy_models;
                }
            }
            return GEMINI_MODEL_PRESETS.iter().map(|s| s.to_string()).collect();
        }
        ("openai", ProviderAuthMethod::OAuth | ProviderAuthMethod::Cli) => {
            let live_codex = fetch_openai_codex_models_cached().await;
            if !live_codex.is_empty() {
                return live_codex;
            }
            return OPENAI_CODEX_OAUTH_MODELS
                .iter()
                .map(|s| s.to_string())
                .collect();
        }
        ("anthropic", ProviderAuthMethod::Cli) => {
            let live_claude = fetch_claude_cli_models_cached().await;
            if !live_claude.is_empty() {
                return live_claude;
            }
            return CLAUDE_CLI_MODELS.iter().map(|s| s.to_string()).collect();
        }
        _ => {}
    }

    use super::model_fetcher;

    let dynamic = model_fetcher::fetch_provider_models(provider, api_key, base_url).await;
    if !dynamic.is_empty() {
        dynamic
    } else {
        // Network/auth error → fall back to static presets.
        model_options_for_provider(config, provider)
    }
}

const CLAUDE_CLI_MODELS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(600);

static CLAUDE_CLI_MODELS_CACHE: std::sync::LazyLock<
    std::sync::Mutex<Option<(std::time::Instant, Vec<String>)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

/// Fetches the live list of models supported by the locally installed official
/// `claude` CLI using its documented `stream-json` `initialize` control request
/// (zero tokens consumed, no credential harvesting), cached for 10 minutes.
pub async fn fetch_claude_cli_models_cached() -> Vec<String> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    if let Ok(guard) = CLAUDE_CLI_MODELS_CACHE.lock()
        && let Some((ts, ref cached)) = *guard
        && ts.elapsed() < CLAUDE_CLI_MODELS_CACHE_TTL
        && !cached.is_empty()
    {
        return cached.clone();
    }

    let Some((_, binary_path)) = crate::provider_auth::resolve_installed_cli_binary("anthropic")
    else {
        return Vec::new();
    };

    let fetch_task = tokio::task::spawn_blocking(move || {
        let mut child = Command::new(&binary_path)
            .args([
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;

        if let Some(mut stdin) = child.stdin.take() {
            let init_msg = b"{\"type\":\"control_request\",\"request_id\":\"mint_models_init\",\"request\":{\"subtype\":\"initialize\"}}\n";
            let _ = stdin.write_all(init_msg);
            let _ = stdin.flush();
        }

        let stdout = child.stdout.take()?;
        let reader = BufReader::new(stdout);
        let mut found = Vec::new();
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
                continue;
            };
            if val.get("type").and_then(serde_json::Value::as_str) == Some("control_response") {
                found = parse_claude_cli_init_models_json(&val);
                break;
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        Some(found)
    });

    let models = tokio::time::timeout(std::time::Duration::from_secs(6), fetch_task)
        .await
        .ok()
        .and_then(|res| res.ok())
        .flatten()
        .unwrap_or_default();

    if !models.is_empty()
        && let Ok(mut guard) = CLAUDE_CLI_MODELS_CACHE.lock()
    {
        *guard = Some((std::time::Instant::now(), models.clone()));
    }
    models
}

/// Parses the `control_response` JSON from `claude -p --input-format stream-json --output-format stream-json`,
/// extracting deduplicated model IDs (preferring `resolvedModel` over alias `value`) in order.
pub(crate) fn parse_claude_cli_init_models_json(val: &serde_json::Value) -> Vec<String> {
    let Some(entries) = val
        .get("response")
        .and_then(|r| r.get("response"))
        .and_then(|r| r.get("models"))
        .and_then(serde_json::Value::as_array)
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in entries {
        let resolved = item
            .get("resolvedModel")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let value = item
            .get("value")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "default");

        let Some(model_id) = resolved.or(value) else {
            continue;
        };
        if !out.iter().any(|existing: &String| existing == model_id) {
            out.push(model_id.to_string());
        }
    }
    out
}

const OPENAI_CODEX_MODELS_URL: &str =
    "https://chatgpt.com/backend-api/codex/models?client_version=99.0.0";
const OPENAI_CODEX_MODELS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(600);

struct OpenAiCodexModelsCacheEntry {
    account_key: String,
    fetched_at: std::time::Instant,
    models: Vec<String>,
}

static OPENAI_CODEX_MODELS_CACHE: std::sync::LazyLock<
    std::sync::Mutex<Option<OpenAiCodexModelsCacheEntry>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

/// Fetches the live list of Codex models available to the currently authenticated
/// ChatGPT Subscription account (`chatgpt.com/backend-api/codex/models`), cached
/// per account for 10 minutes. Returns an empty `Vec` if not signed in or offline.
pub async fn fetch_openai_codex_models_cached() -> Vec<String> {
    use crate::provider_auth::{
        load_stored_token, read_codex_cli_credentials, send_with_oauth_retry,
    };

    let Some(token_preview) = load_stored_token("openai").or_else(read_codex_cli_credentials)
    else {
        return Vec::new();
    };
    let account_key = token_preview
        .account_id
        .clone()
        .or(token_preview.email.clone())
        .unwrap_or_else(|| "default".to_string());

    if let Ok(guard) = OPENAI_CODEX_MODELS_CACHE.lock()
        && let Some(ref entry) = *guard
        && entry.account_key == account_key
        && entry.fetched_at.elapsed() < OPENAI_CODEX_MODELS_CACHE_TTL
        && !entry.models.is_empty()
    {
        return entry.models.clone();
    }

    let client = crate::HTTP_CLIENT.clone();
    let Ok((resp, rec)) = send_with_oauth_retry(&client, "openai", |record| {
        let mut req = client
            .get(OPENAI_CODEX_MODELS_URL)
            .timeout(std::time::Duration::from_secs(6))
            .bearer_auth(&record.access_token)
            .header("originator", "mint_agent");
        if let Some(acct) = record
            .account_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            req = req.header("chatgpt-account-id", acct);
        }
        req
    })
    .await
    else {
        return Vec::new();
    };

    if !resp.status().is_success() {
        return Vec::new();
    }

    let Ok(payload) = resp.json::<serde_json::Value>().await else {
        return Vec::new();
    };

    let models = parse_openai_codex_models_json(&payload);
    if !models.is_empty()
        && let Ok(mut guard) = OPENAI_CODEX_MODELS_CACHE.lock()
    {
        let resolved_key = rec.account_id.or(rec.email).unwrap_or(account_key);
        *guard = Some(OpenAiCodexModelsCacheEntry {
            account_key: resolved_key,
            fetched_at: std::time::Instant::now(),
            models: models.clone(),
        });
    }
    models
}

/// Parses `chatgpt.com/backend-api/codex/models` JSON, keeping entries with
/// `visibility == "list"` ordered by ascending `priority` and deduplicated.
pub(crate) fn parse_openai_codex_models_json(val: &serde_json::Value) -> Vec<String> {
    let Some(entries) = val.get("models").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };

    let mut listed: Vec<(i64, usize, String)> = Vec::new();
    for (idx, item) in entries.iter().enumerate() {
        let visibility = item
            .get("visibility")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        if visibility != "list" {
            continue;
        }
        if item
            .get("supported_in_api")
            .and_then(serde_json::Value::as_bool)
            == Some(false)
        {
            continue;
        }
        let Some(slug) = item
            .get("slug")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let priority = item
            .get("priority")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(i64::MAX);
        listed.push((priority, idx, slug.to_string()));
    }

    listed.sort_by_key(|(prio, idx, _)| (*prio, *idx));

    let mut out = Vec::new();
    for (_, _, slug) in listed {
        if !out.contains(&slug) {
            out.push(slug);
        }
    }
    out
}

struct AgyModelCatalog {
    base_models: Vec<String>,
    raw_variants: Vec<String>,
}

static AGY_MODELS_CACHE: std::sync::LazyLock<
    std::sync::Mutex<Option<(std::time::Instant, AgyModelCatalog)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

const AGY_MODELS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(600);
const AGY_EFFORT_SUFFIXES: &[&str] = &["-xhigh", "-high", "-medium", "-low"];

/// Strips an `agy` effort suffix (`-low`, `-medium`, `-high`, `-xhigh`) from a raw
/// model ID, returning `(base_id, Option<effort_suffix_without_dash>)`.
pub(crate) fn strip_agy_effort_suffix(id: &str) -> (&str, Option<&str>) {
    for suffix in AGY_EFFORT_SUFFIXES {
        if let Some(base) = id.strip_suffix(suffix) {
            if !base.is_empty() {
                return (base, Some(&suffix[1..]));
            }
        }
    }
    (id, None)
}

/// Runs `agy models` and caches both the grouped base model IDs (for UI display)
/// and the raw effort-suffixed variants (for exact CLI invocation) for 10 minutes.
pub async fn fetch_agy_models_cached() -> Vec<String> {
    if let Ok(guard) = AGY_MODELS_CACHE.lock() {
        if let Some((ts, ref catalog)) = *guard {
            if ts.elapsed() < AGY_MODELS_CACHE_TTL && !catalog.base_models.is_empty() {
                return catalog.base_models.clone();
            }
        }
    }

    let fetched = tokio::task::spawn_blocking(|| {
        let output = std::process::Command::new("agy")
            .arg("models")
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let raw_variants = parse_agy_raw_models_output(&stdout);
        if raw_variants.is_empty() {
            return None;
        }
        let base_models = group_agy_base_models(&raw_variants);
        Some(AgyModelCatalog {
            base_models,
            raw_variants,
        })
    })
    .await
    .ok()
    .flatten();

    if let Some(catalog) = fetched {
        let out = catalog.base_models.clone();
        if let Ok(mut guard) = AGY_MODELS_CACHE.lock() {
            *guard = Some((std::time::Instant::now(), catalog));
        }
        return out;
    }
    Vec::new()
}

/// Parses stdout from `agy models`, stripping spinner `\r` progress lines and
/// returning the raw model IDs from column 1.
pub(crate) fn parse_agy_raw_models_output(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in raw.lines() {
        let line = raw_line.rsplit('\r').next().unwrap_or(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        let Some(token) = line.split_whitespace().next() else {
            continue;
        };
        let looks_like_id = token.contains('-')
            && token
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
        if looks_like_id && !out.iter().any(|existing| existing == token) {
            out.push(token.to_string());
        }
    }
    out
}

/// Collapses effort-suffixed `agy` model IDs (e.g. `gemini-4-hydrogen-low/medium/high/xhigh`)
/// into unique base model IDs (`gemini-4-hydrogen`) while preserving order.
pub(crate) fn group_agy_base_models(raw_ids: &[String]) -> Vec<String> {
    let mut grouped = Vec::new();
    for id in raw_ids {
        let (base, _) = strip_agy_effort_suffix(id);
        if !grouped.iter().any(|existing| existing == base) {
            grouped.push(base.to_string());
        }
    }
    grouped
}

/// Returns true if `model_id` is a valid `agy` CLI model slug (either a grouped
/// base model like `gemini-4-hydrogen` or a raw variant like `gemini-4-hydrogen-medium`).
pub fn is_known_agy_model(model_id: &str) -> bool {
    let trimmed = model_id.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Ok(guard) = AGY_MODELS_CACHE.lock() {
        if let Some((_, ref catalog)) = *guard {
            if catalog.base_models.iter().any(|m| m == trimmed)
                || catalog.raw_variants.iter().any(|m| m == trimmed)
            {
                return true;
            }
        }
    }
    trimmed.starts_with("gemini-4-")
        || trimmed.starts_with("gemini-pro-orchestrator")
        || trimmed.starts_with("claude-opus-5-5")
        || trimmed.starts_with("claude-sonnet-5-5")
}

/// Resolves a Mint model ID + `(thinking_enabled, thinking_effort)` into the exact
/// `--model` slug expected by `agy` CLI.
///
/// - Base models like `gemini-4-hydrogen` + `("medium")` → `"gemini-4-hydrogen-medium"`.
/// - `extra_high` maps to `-xhigh` when supported (`gemini-4-neon`, `gemini-4-hydrogen`,
///   or present in the live `agy models` cache), otherwise safely falls back to `-high`.
/// - Orchestrator models and already-suffixed legacy IDs pass through verbatim.
pub fn resolve_agy_model_with_effort(
    model_id: &str,
    thinking_enabled: bool,
    effort: &str,
) -> Option<String> {
    let trimmed = model_id.trim();
    if !is_known_agy_model(trimmed) {
        return None;
    }
    // Already has an explicit effort suffix or is an orchestrator model.
    if strip_agy_effort_suffix(trimmed).1.is_some()
        || trimmed.starts_with("gemini-pro-orchestrator")
    {
        return Some(trimmed.to_string());
    }

    let desired_suffix = if !thinking_enabled {
        "low"
    } else {
        match effort.trim().to_ascii_lowercase().as_str() {
            "low" => "low",
            "medium" => "medium",
            "high" => "high",
            "extra_high" | "xhigh" | "max" => "xhigh",
            _ => "medium",
        }
    };

    let candidate = format!("{trimmed}-{desired_suffix}");
    if desired_suffix == "xhigh" {
        let supports_xhigh = if let Ok(guard) = AGY_MODELS_CACHE.lock() {
            if let Some((_, ref catalog)) = *guard {
                catalog.raw_variants.iter().any(|v| v == &candidate)
            } else {
                trimmed == "gemini-4-neon" || trimmed == "gemini-4-hydrogen"
            }
        } else {
            trimmed == "gemini-4-neon" || trimmed == "gemini-4-hydrogen"
        };
        if !supports_xhigh {
            return Some(format!("{trimmed}-high"));
        }
    }

    Some(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_free_model() {
        assert!(is_free_model("deepseek/deepseek-v4-flash-0731:free"));
        assert!(is_free_model("meta-llama/llama-3.3-70b-instruct:free"));
        assert!(is_free_model("qwen/qwen3.8-27b:free"));
        assert!(!is_free_model("anthropic/claude-3.7-sonnet"));
        assert!(!is_free_model("openai/gpt-4o"));
    }

    #[test]
    fn test_openrouter_popular_models_list() {
        assert!(OPENROUTER_POPULAR_MODELS.contains(&"anthropic/claude-3.7-sonnet"));
        assert!(OPENROUTER_POPULAR_MODELS.contains(&"openai/gpt-4o"));
        assert!(OPENROUTER_POPULAR_MODELS.contains(&"deepseek/deepseek-r1"));
        assert!(OPENROUTER_POPULAR_MODELS.contains(&"google/gemini-2.5-flash"));
    }

    #[test]
    fn test_parse_agy_models_output_strips_spinner_and_groups_base_ids() {
        let raw = "\r⠋ Fetching available models...\r⠙ Fetching available models...\rgemini-4-neon-high             Gemini 4 Neon (High)\ngemini-4-neon-medium           Gemini 4 Neon (Medium)\ngemini-4-neon-xhigh            Gemini 4 Neon (XHigh)\ngemini-pro-orchestrator-neon   Orchestrator (Neon)\nclaude-opus-5-5-high           Claude Opus 5.5 (High)\nclaude-opus-5-5-medium         Claude Opus 5.5 (Medium)\n";
        let raw_ids = parse_agy_raw_models_output(raw);
        assert_eq!(raw_ids.len(), 6);
        let grouped = group_agy_base_models(&raw_ids);
        assert_eq!(
            grouped,
            vec![
                "gemini-4-neon",
                "gemini-pro-orchestrator-neon",
                "claude-opus-5-5",
            ]
        );
    }

    #[test]
    fn test_resolve_agy_model_with_effort_maps_and_clamps_xhigh() {
        assert_eq!(
            resolve_agy_model_with_effort("gemini-4-hydrogen", true, "medium").as_deref(),
            Some("gemini-4-hydrogen-medium")
        );
        assert_eq!(
            resolve_agy_model_with_effort("gemini-4-hydrogen", true, "extra_high").as_deref(),
            Some("gemini-4-hydrogen-xhigh")
        );
        // claude-opus-5-5 does not have xhigh → clamps to high
        assert_eq!(
            resolve_agy_model_with_effort("claude-opus-5-5", true, "extra_high").as_deref(),
            Some("claude-opus-5-5-high")
        );
        // Thinking OFF maps to low
        assert_eq!(
            resolve_agy_model_with_effort("gemini-4-neon", false, "high").as_deref(),
            Some("gemini-4-neon-low")
        );
        // Orchestrator passes through untouched
        assert_eq!(
            resolve_agy_model_with_effort("gemini-pro-orchestrator-neon", true, "high").as_deref(),
            Some("gemini-pro-orchestrator-neon")
        );
        // Non-agy API model returns None so agy uses its default safely
        assert_eq!(
            resolve_agy_model_with_effort("gemini-3.5-flash-lite", true, "medium"),
            None
        );
    }

    #[test]
    fn test_parse_openai_codex_models_json_filters_visibility_and_sorts_by_priority() {
        let payload = serde_json::json!({
            "models": [
                { "slug": "gpt-reserve", "visibility": "hide", "priority": 1, "supported_in_api": true },
                { "slug": "gpt-5.6-luna", "visibility": "list", "priority": 4, "supported_in_api": true },
                { "slug": "gpt-6-luna", "visibility": "list", "priority": 2, "supported_in_api": true },
                { "slug": "gpt-6-luna", "visibility": "list", "priority": 3, "supported_in_api": true },
                { "slug": "codex-auto-review", "visibility": "hide", "priority": 5, "supported_in_api": true },
                { "slug": "disabled-model", "visibility": "list", "priority": 1, "supported_in_api": false }
            ]
        });

        let parsed = parse_openai_codex_models_json(&payload);
        assert_eq!(parsed, vec!["gpt-6-luna", "gpt-5.6-luna"]);
    }

    #[test]
    fn test_parse_claude_cli_init_models_json_deduplicates_and_preserves_order() {
        let payload = serde_json::json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": "mint_models_init",
                "response": {
                    "models": [
                        { "value": "default", "resolvedModel": "claude-opus-5-5" },
                        { "value": "opus", "resolvedModel": "claude-opus-5-5" },
                        { "value": "claude-fable-5-1[1m]", "resolvedModel": "claude-fable-5-1" },
                        { "value": "sonnet", "resolvedModel": "claude-sonnet-5-5" },
                        { "value": "haiku", "resolvedModel": "claude-haiku-4-5-20251001" }
                    ]
                }
            }
        });

        let parsed = parse_claude_cli_init_models_json(&payload);
        assert_eq!(
            parsed,
            vec![
                "claude-opus-5-5",
                "claude-fable-5-1",
                "claude-sonnet-5-5",
                "claude-haiku-4-5-20251001"
            ]
        );
    }

    #[tokio::test]
    async fn test_auth_method_aware_models_for_oauth_and_cli() {
        let cfg = MintConfig::default();
        let openai_oauth =
            model_options_for_provider_with_auth_async(&cfg, "openai", "", None, Some("oauth"))
                .await;
        assert!(!openai_oauth.is_empty());

        let claude_cli =
            model_options_for_provider_with_auth_async(&cfg, "anthropic", "", None, Some("cli"))
                .await;
        assert!(!claude_cli.is_empty());
        assert!(claude_cli.iter().any(|m| m.starts_with("claude-")));
    }
}
