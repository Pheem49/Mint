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

/// Preset models supported by OpenAI's official `codex` CLI bridge.
pub const OPENAI_CODEX_CLI_MODELS: &[&str] = &[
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

/// Fallback preset models for OpenCode CLI (`opencode run --model ...`) when
/// `opencode models` cannot be queried live.
pub const OPENCODE_CLI_MODELS: &[&str] = &[
    "opencode/big-pickle",
    "opencode/deepseek-v4.1-flash-free",
    "opencode/mimo-v2.6-flash-free",
];

/// Fallback preset models for OpenCode Zen API (`https://opencode.ai/zen/v1/models`)
/// when the live catalog cannot be fetched.
pub const OPENCODE_API_MODELS: &[&str] = &[
    "big-pickle",
    "deepseek-v4.1-flash-free",
    "mimo-v2.6-flash-free",
    "claude-sonnet-4-5",
    "gpt-5.4",
    "gemini-3.5-flash",
];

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
    lower.ends_with(":free")
        || lower.contains(":free")
        || lower.ends_with("-free")
        || crate::chat::is_opencode_zen_free_model(model_id)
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
        "opencode" => "OpenCode".into(),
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
        "opencode" => {
            if crate::provider_auth::auth_method_for_provider(config, "opencode")
                == crate::provider_auth::ProviderAuthMethod::ApiKey
            {
                OPENCODE_API_MODELS
            } else {
                OPENCODE_CLI_MODELS
            }
        }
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
        "opencode" => (&config.opencode_api_key, None),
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
        ("openai", ProviderAuthMethod::Cli) => {
            let live_codex = fetch_codex_cli_models_cached().await;
            if !live_codex.is_empty() {
                return live_codex;
            }
            return OPENAI_CODEX_CLI_MODELS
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
        ("opencode", ProviderAuthMethod::ApiKey) => {
            let live_zen = crate::chat::fetch_opencode_zen_models_cached(api_key).await;
            if !live_zen.is_empty() {
                return live_zen;
            }
            return OPENCODE_API_MODELS.iter().map(|s| s.to_string()).collect();
        }
        ("opencode", _) => {
            let live_opencode = fetch_opencode_cli_models_cached().await;
            if !live_opencode.is_empty() {
                return live_opencode;
            }
            return OPENCODE_CLI_MODELS.iter().map(|s| s.to_string()).collect();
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

/// In-memory TTL cache with async in-flight coalescing (singleflight) for CLI
/// model probes (`agy`, `codex`, `claude`, `opencode`). Prevents overlapping
/// subprocess spawns when multiple UI callers warm the same provider at once.
struct CliModelCache<T> {
    ttl: std::time::Duration,
    entry: std::sync::Mutex<Option<(std::time::Instant, T)>>,
    in_flight: tokio::sync::Mutex<()>,
}

impl<T: Clone> CliModelCache<T> {
    fn new(ttl: std::time::Duration) -> Self {
        Self {
            ttl,
            entry: std::sync::Mutex::new(None),
            in_flight: tokio::sync::Mutex::new(()),
        }
    }

    fn get_fresh(&self) -> Option<T> {
        let guard = self.entry.lock().ok()?;
        let (ts, value) = guard.as_ref()?;
        (ts.elapsed() < self.ttl).then(|| value.clone())
    }

    fn set(&self, value: T) {
        if let Ok(mut guard) = self.entry.lock() {
            *guard = Some((std::time::Instant::now(), value));
        }
    }

    fn clear(&self) {
        if let Ok(mut guard) = self.entry.lock() {
            *guard = None;
        }
    }

    fn with_cached<R>(&self, f: impl FnOnce(&T) -> R) -> Option<R> {
        let guard = self.entry.lock().ok()?;
        guard.as_ref().map(|(_, value)| f(value))
    }

    async fn get_or_fetch<F, Fut>(&self, fetch: F) -> Option<T>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Option<T>>,
    {
        if let Some(cached) = self.get_fresh() {
            return Some(cached);
        }
        let _guard = self.in_flight.lock().await;
        if let Some(cached) = self.get_fresh() {
            return Some(cached);
        }
        let fetched = fetch().await?;
        self.set(fetched.clone());
        Some(fetched)
    }
}

/// Clears cached model lists (both CLI probe caches and HTTP API caches) for
/// `provider`, or for all providers when `provider` is empty or `"all"`.
pub fn invalidate_provider_models_cache(provider: &str) {
    let normalized = provider.trim().to_ascii_lowercase();
    let clear_all = normalized.is_empty() || normalized == "all";
    if clear_all || normalized == "gemini" {
        AGY_MODELS_CACHE.clear();
        super::model_fetcher::invalidate_cache("gemini_oauth");
    }
    if clear_all || normalized == "openai" {
        CODEX_CLI_MODELS_CACHE.clear();
    }
    if clear_all || normalized == "anthropic" {
        CLAUDE_CLI_MODELS_CACHE.clear();
    }
    if clear_all || normalized == "opencode" {
        OPENCODE_CLI_MODELS_CACHE.clear();
        crate::chat::invalidate_opencode_zen_models_cache();
    }
    if clear_all {
        super::model_fetcher::invalidate_all();
    } else {
        super::model_fetcher::invalidate_cache(&normalized);
    }
}

const CODEX_CLI_MODELS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(600);

static CODEX_CLI_MODELS_CACHE: std::sync::LazyLock<CliModelCache<Vec<String>>> =
    std::sync::LazyLock::new(|| CliModelCache::new(CODEX_CLI_MODELS_CACHE_TTL));

/// Fetches the live list of models supported by the locally installed official
/// `codex` CLI via its documented `codex app-server` JSON-RPC `model/list`
/// method (zero tokens consumed, no credential harvesting), cached for 10 minutes.
pub async fn fetch_codex_cli_models_cached() -> Vec<String> {
    CODEX_CLI_MODELS_CACHE
        .get_or_fetch(|| async {
            let payload = crate::system::codex_app_server::call_codex_rpc(
                "model/list",
                serde_json::json!({ "includeHidden": false }),
            )
            .await
            .ok()?;
            let models = parse_codex_app_server_models_json(&payload);
            (!models.is_empty()).then_some(models)
        })
        .await
        .unwrap_or_default()
}

/// Parses a `codex app-server` `model/list` JSON-RPC result payload, supporting
/// both `result.data` and `result.models` container shapes, filtering hidden /
/// unsupported entries, sorting by ascending `priority` if present, and deduplicating.
pub(crate) fn parse_codex_app_server_models_json(val: &serde_json::Value) -> Vec<String> {
    let entries = val
        .get("models")
        .or_else(|| val.get("data"))
        .and_then(serde_json::Value::as_array)
        .or_else(|| val.as_array());
    let Some(entries) = entries else {
        return Vec::new();
    };

    let mut listed: Vec<(i64, usize, String)> = Vec::new();
    for (idx, item) in entries.iter().enumerate() {
        if item.get("hidden").and_then(serde_json::Value::as_bool) == Some(true) {
            continue;
        }
        if item
            .get("visibility")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|v| v.eq_ignore_ascii_case("hide") || v.eq_ignore_ascii_case("hidden"))
        {
            continue;
        }
        if item
            .get("supportedInApi")
            .or_else(|| item.get("supported_in_api"))
            .and_then(serde_json::Value::as_bool)
            == Some(false)
        {
            continue;
        }
        let Some(model_id) = item
            .get("slug")
            .or_else(|| item.get("model"))
            .or_else(|| item.get("id"))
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
        listed.push((priority, idx, model_id.to_string()));
    }

    listed.sort_by_key(|(prio, idx, _)| (*prio, *idx));

    let mut out = Vec::new();
    for (_, _, model_id) in listed {
        if !out.contains(&model_id) {
            out.push(model_id);
        }
    }
    out
}

const CLAUDE_CLI_MODELS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(600);

static CLAUDE_CLI_MODELS_CACHE: std::sync::LazyLock<CliModelCache<Vec<String>>> =
    std::sync::LazyLock::new(|| CliModelCache::new(CLAUDE_CLI_MODELS_CACHE_TTL));

/// Fetches the live list of models supported by the locally installed official
/// `claude` CLI using its documented `stream-json` `initialize` control request
/// (zero tokens consumed, no credential harvesting), cached for 10 minutes.
pub async fn fetch_claude_cli_models_cached() -> Vec<String> {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    CLAUDE_CLI_MODELS_CACHE
        .get_or_fetch(|| async {
            let (_, binary_path) = crate::provider_auth::resolve_installed_cli_binary("anthropic")?;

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
                    if val.get("type").and_then(serde_json::Value::as_str)
                        == Some("control_response")
                    {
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

            (!models.is_empty()).then_some(models)
        })
        .await
        .unwrap_or_default()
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

#[derive(Clone)]
struct AgyModelCatalog {
    base_models: Vec<String>,
    raw_variants: Vec<String>,
}

static AGY_MODELS_CACHE: std::sync::LazyLock<CliModelCache<AgyModelCatalog>> =
    std::sync::LazyLock::new(|| CliModelCache::new(AGY_MODELS_CACHE_TTL));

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
    AGY_MODELS_CACHE
        .get_or_fetch(|| async {
            let output = crate::system::cli_probe::run_cli_output_with_timeout(
                "agy",
                &["models"],
                crate::system::cli_probe::CLI_PROBE_TIMEOUT,
            )
            .await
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
        .map(|catalog| catalog.base_models)
        .unwrap_or_default()
}

const OPENCODE_CLI_MODELS_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(600);
const OPENCODE_CLI_MODELS_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

static OPENCODE_CLI_MODELS_CACHE: std::sync::LazyLock<CliModelCache<Vec<String>>> =
    std::sync::LazyLock::new(|| CliModelCache::new(OPENCODE_CLI_MODELS_CACHE_TTL));

/// Runs `opencode models` (via the resolved `opencode` binary path so Desktop GUI
/// launches that omit `~/.opencode/bin` from `PATH` still succeed) and caches the
/// resulting `provider/model` IDs for 10 minutes.
pub async fn fetch_opencode_cli_models_cached() -> Vec<String> {
    OPENCODE_CLI_MODELS_CACHE
        .get_or_fetch(|| async {
            let (_, binary_path) = crate::provider_auth::resolve_installed_cli_binary("opencode")?;
            let binary_str = binary_path.to_string_lossy().to_string();

            let output = crate::system::cli_probe::run_cli_output_with_timeout(
                &binary_str,
                &["models"],
                OPENCODE_CLI_MODELS_PROBE_TIMEOUT,
            )
            .await
            .ok()?;

            if !output.status.success() {
                return None;
            }
            let models = parse_opencode_models_output(&String::from_utf8_lossy(&output.stdout));
            (!models.is_empty()).then_some(models)
        })
        .await
        .unwrap_or_default()
}

/// Parses stdout from `opencode models`, extracting deduplicated `provider/model`
/// IDs while skipping empty lines or non-model diagnostic lines.
pub(crate) fn parse_opencode_models_output(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in raw.lines() {
        let line = raw_line.rsplit('\r').next().unwrap_or(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        // `opencode models` emits one `provider/model` identifier per line (no spaces).
        if line.contains(char::is_whitespace) || !line.contains('/') {
            continue;
        }
        let valid_chars = line.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b':' | b'#')
        });
        if valid_chars && !out.iter().any(|existing: &String| existing == line) {
            out.push(line.to_string());
        }
    }
    out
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
    if AGY_MODELS_CACHE
        .with_cached(|catalog| {
            catalog.base_models.iter().any(|m| m == trimmed)
                || catalog.raw_variants.iter().any(|m| m == trimmed)
        })
        .unwrap_or(false)
    {
        return true;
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
        let supports_xhigh = AGY_MODELS_CACHE
            .with_cached(|catalog| catalog.raw_variants.iter().any(|v| v == &candidate))
            .unwrap_or_else(|| trimmed == "gemini-4-neon" || trimmed == "gemini-4-hydrogen");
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

    #[test]
    fn test_parse_codex_app_server_models_json_supports_models_and_data_shapes() {
        let models_payload = serde_json::json!({
            "models": [
                { "slug": "gpt-secret", "visibility": "hide", "priority": 1 },
                { "slug": "gpt-5.6-luna", "visibility": "list", "priority": 4 },
                { "slug": "gpt-6-luna", "visibility": "list", "priority": 2 },
                { "slug": "gpt-6-luna", "visibility": "list", "priority": 3 },
                { "slug": "disabled-model", "supportedInApi": false, "priority": 1 }
            ]
        });
        assert_eq!(
            parse_codex_app_server_models_json(&models_payload),
            vec!["gpt-6-luna", "gpt-5.6-luna"]
        );

        let data_payload = serde_json::json!({
            "data": [
                { "id": "gpt-5.3-codex", "hidden": false },
                { "id": "gpt-internal", "hidden": true },
                { "model": "gpt-5.2-codex" },
                { "id": "gpt-5.3-codex" }
            ]
        });
        assert_eq!(
            parse_codex_app_server_models_json(&data_payload),
            vec!["gpt-5.3-codex", "gpt-5.2-codex"]
        );
    }

    #[tokio::test]
    async fn test_auth_method_aware_models_for_cli() {
        let cfg = MintConfig::default();
        let openai_cli =
            model_options_for_provider_with_auth_async(&cfg, "openai", "", None, Some("cli")).await;
        assert!(!openai_cli.is_empty());

        let claude_cli =
            model_options_for_provider_with_auth_async(&cfg, "anthropic", "", None, Some("cli"))
                .await;
        assert!(!claude_cli.is_empty());
        assert!(claude_cli.iter().any(|m| m.starts_with("claude-")));

        let opencode_cli =
            model_options_for_provider_with_auth_async(&cfg, "opencode", "", None, Some("cli"))
                .await;
        assert!(!opencode_cli.is_empty());
        assert!(opencode_cli.iter().all(|m| m.contains('/')));
    }

    #[test]
    fn parses_opencode_models_output_and_detects_free_models() {
        let sample = "\nINFO starting service...\nopencode/big-pickle\nopencode/deepseek-v4.1-flash-free\nanthropic/claude-sonnet-4-5\nopencode/big-pickle\nnot a model line\n";
        assert_eq!(
            parse_opencode_models_output(sample),
            vec![
                "opencode/big-pickle",
                "opencode/deepseek-v4.1-flash-free",
                "anthropic/claude-sonnet-4-5",
            ]
        );
        assert!(is_free_model("opencode/deepseek-v4.1-flash-free"));
        assert!(is_free_model("meta-llama/llama-3.3-70b-instruct:free"));
        assert!(is_free_model("opencode/big-pickle"));
        assert!(!is_free_model("anthropic/claude-sonnet-4-5"));
    }

    #[tokio::test]
    async fn cli_model_cache_coalesces_concurrent_fetches_into_one_probe() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cache = CliModelCache::new(std::time::Duration::from_secs(60));
        let calls = Arc::new(AtomicUsize::new(0));

        let c1 = calls.clone();
        let c2 = calls.clone();
        let (r1, r2) = tokio::join!(
            cache.get_or_fetch(move || {
                let c = c1.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                    Some(vec!["gemini-4-neon".to_string()])
                }
            }),
            cache.get_or_fetch(move || {
                let c = c2.clone();
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                    Some(vec!["gemini-4-neon".to_string()])
                }
            })
        );

        assert_eq!(r1, Some(vec!["gemini-4-neon".to_string()]));
        assert_eq!(r2, Some(vec!["gemini-4-neon".to_string()]));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "concurrent cold fetches must share a single in-flight probe"
        );
    }

    #[tokio::test]
    async fn cli_model_cache_clear_forces_fresh_fetch() {
        let cache = CliModelCache::new(std::time::Duration::from_secs(60));
        let first = cache
            .get_or_fetch(|| async { Some(vec!["gemini-4-hydrogen".to_string()]) })
            .await;
        assert_eq!(first, Some(vec!["gemini-4-hydrogen".to_string()]));

        // Before clear, warm cache returns previous entry without running closure.
        let cached = cache
            .get_or_fetch(|| async { Some(vec!["gemini-4-neon".to_string()]) })
            .await;
        assert_eq!(cached, Some(vec!["gemini-4-hydrogen".to_string()]));

        // After clear, closure runs and refreshes the cache.
        cache.clear();
        let refreshed = cache
            .get_or_fetch(|| async {
                Some(vec![
                    "gemini-4-neon".to_string(),
                    "gemini-4-hydrogen".to_string(),
                ])
            })
            .await;
        assert_eq!(
            refreshed,
            Some(vec![
                "gemini-4-neon".to_string(),
                "gemini-4-hydrogen".to_string(),
            ])
        );
    }

    #[test]
    fn invalidate_provider_models_cache_clears_agy_cache() {
        AGY_MODELS_CACHE.set(AgyModelCatalog {
            base_models: vec!["gemini-4-hydrogen".to_string()],
            raw_variants: vec!["gemini-4-hydrogen-medium".to_string()],
        });
        assert!(AGY_MODELS_CACHE.get_fresh().is_some());

        invalidate_provider_models_cache("gemini");
        assert!(AGY_MODELS_CACHE.get_fresh().is_none());
    }
}
