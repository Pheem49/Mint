//! Deep OpenCode provider module supporting dual authentication:
//!
//! 1. **CLI Bridge (`opencode_auth_method == "cli"`)** — delegates to the locally
//!    installed `opencode` CLI (`opencode run --format json`).
//! 2. **OpenCode Zen API (`opencode_auth_method == "api_key"`)** — queries
//!    `https://opencode.ai/zen/v1/models` to discover live chat models and
//!    routes each model to its native vendor protocol (`chat-completions`,
//!    `messages`, `generate-content`, or `responses`) using Mint's existing
//!    streaming adapters with full Native Agent Loop support.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use reqwest::Client;
use serde_json::Value;

use super::anthropic::{call_anthropic_at, stream_anthropic_at};
use super::cli_bridge::stream_cli_reply;
use super::gemini::{call_gemini_at, stream_gemini_at};
use super::openai::{call_openai_at, stream_openai_at};
use super::openai_responses::{call_openai_responses_at, stream_openai_responses_at};
use super::{ProviderReply, provider_key, required_key};
use crate::provider_auth::{ProviderAuthMethod, auth_method_for_provider};
use crate::{ChatError, ChatRequest, ChatStreamEvent, MintConfig};

pub const OPENCODE_ZEN_MODELS_URL: &str = "https://opencode.ai/zen/v1/models";
pub const OPENCODE_ZEN_DEFAULT_MODEL: &str = "big-pickle";

const OPENCODE_ZEN_OPENAI_BASE_URL: &str = "https://opencode.ai/inference/openai/v1";
const OPENCODE_ZEN_ANTHROPIC_BASE_URL: &str = "https://opencode.ai/inference/anthropic/v1";
const OPENCODE_ZEN_GOOGLE_BASE_URL: &str = "https://opencode.ai/inference/google/v1beta";

const ZEN_CATALOG_TTL: Duration = Duration::from_secs(60 * 60); // 1 hour

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenCodeZenProtocol {
    ChatCompletions,
    Messages,
    GenerateContent,
    Responses,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenCodeZenModelInfo {
    pub id: String,
    pub protocol: OpenCodeZenProtocol,
    pub base_url: String,
    pub context_limit: Option<usize>,
    pub is_free: bool,
}

#[derive(Default)]
struct ZenCatalogCache {
    fetched_at: Option<Instant>,
    ordered_ids: Vec<String>,
    by_id: HashMap<String, OpenCodeZenModelInfo>,
}

static ZEN_CATALOG_CACHE: LazyLock<Mutex<ZenCatalogCache>> =
    LazyLock::new(|| Mutex::new(ZenCatalogCache::default()));

/// Normalizes a configured OpenCode model string for OpenCode Zen API calls.
///
/// OpenCode CLI models include a `provider/` prefix (e.g. `opencode/big-pickle`),
/// whereas OpenCode Zen endpoints expect bare model IDs (e.g. `big-pickle`).
pub fn normalize_opencode_zen_model_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return OPENCODE_ZEN_DEFAULT_MODEL.to_string();
    }
    let stripped = trimmed
        .strip_prefix("opencode/")
        .or_else(|| trimmed.strip_prefix("OPENCODE/"))
        .unwrap_or(trimmed)
        .trim();
    if stripped.is_empty() {
        OPENCODE_ZEN_DEFAULT_MODEL.to_string()
    } else {
        stripped.to_string()
    }
}

/// Resolves `(protocol, base_url)` for a Zen model ID, consulting the cached
/// live `/zen/v1/models` catalog first and falling back to deterministic
/// model-family heuristics when offline or using a custom model ID.
pub fn resolve_opencode_zen_route(model_id: &str) -> (OpenCodeZenProtocol, String) {
    let bare = normalize_opencode_zen_model_id(model_id);
    if let Ok(guard) = ZEN_CATALOG_CACHE.lock()
        && let Some(entry) = guard.by_id.get(&bare)
    {
        return (entry.protocol, entry.base_url.clone());
    }
    infer_opencode_zen_route(&bare)
}

fn infer_opencode_zen_route(bare_model_id: &str) -> (OpenCodeZenProtocol, String) {
    let lower = bare_model_id.trim().to_ascii_lowercase();
    if lower.starts_with("claude-") || lower.contains("claude") {
        (
            OpenCodeZenProtocol::Messages,
            OPENCODE_ZEN_ANTHROPIC_BASE_URL.to_string(),
        )
    } else if lower.starts_with("gemini-") || lower.contains("gemini") {
        (
            OpenCodeZenProtocol::GenerateContent,
            OPENCODE_ZEN_GOOGLE_BASE_URL.to_string(),
        )
    } else if lower.starts_with("gpt-")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.contains("codex")
    {
        (
            OpenCodeZenProtocol::Responses,
            OPENCODE_ZEN_OPENAI_BASE_URL.to_string(),
        )
    } else {
        (
            OpenCodeZenProtocol::ChatCompletions,
            OPENCODE_ZEN_OPENAI_BASE_URL.to_string(),
        )
    }
}

/// Returns the cached Zen context window for `model_id` if known from `/zen/v1/models`.
pub fn opencode_zen_context_window(model_id: &str) -> Option<usize> {
    let bare = normalize_opencode_zen_model_id(model_id);
    ZEN_CATALOG_CACHE
        .lock()
        .ok()
        .and_then(|guard| guard.by_id.get(&bare).and_then(|m| m.context_limit))
}

/// Returns true if `model_id` is known to be free on OpenCode Zen (either via
/// cached pricing metadata or built-in free Zen identifiers like `big-pickle`).
pub fn is_opencode_zen_free_model(model_id: &str) -> bool {
    let bare = normalize_opencode_zen_model_id(model_id);
    if bare.eq_ignore_ascii_case("big-pickle") {
        return true;
    }
    ZEN_CATALOG_CACHE
        .lock()
        .ok()
        .and_then(|guard| guard.by_id.get(&bare).map(|m| m.is_free))
        .unwrap_or(false)
}

/// Fetches and caches live chat models from `https://opencode.ai/zen/v1/models`.
///
/// When `api_key` is non-empty, passes `Authorization: Bearer <key>`; when empty,
/// queries the public catalog so users can preview Zen models before entering a key.
pub async fn fetch_opencode_zen_models_cached(api_key: &str) -> Vec<String> {
    if let Ok(guard) = ZEN_CATALOG_CACHE.lock()
        && guard
            .fetched_at
            .is_some_and(|ts| ts.elapsed() < ZEN_CATALOG_TTL)
        && !guard.ordered_ids.is_empty()
    {
        return guard.ordered_ids.clone();
    }

    let client = crate::HTTP_CLIENT.clone();
    let mut req = client.get(OPENCODE_ZEN_MODELS_URL);
    let trimmed_key = api_key.trim();
    if !trimmed_key.is_empty() {
        req = req.bearer_auth(trimmed_key);
    }

    let resp = match req.send().await {
        Ok(r) if r.status().is_success() => r,
        _ => return Vec::new(),
    };
    let json: Value = match resp.json().await {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };

    let entries = parse_opencode_zen_catalog(&json);
    if entries.is_empty() {
        return Vec::new();
    }

    let ordered_ids: Vec<String> = entries.iter().map(|e| e.id.clone()).collect();
    if let Ok(mut guard) = ZEN_CATALOG_CACHE.lock() {
        guard.fetched_at = Some(Instant::now());
        guard.ordered_ids = ordered_ids.clone();
        guard.by_id = entries.into_iter().map(|e| (e.id.clone(), e)).collect();
    }
    ordered_ids
}

/// Clears the cached OpenCode Zen model catalog so the next lookup fetches live data.
pub fn invalidate_opencode_zen_models_cache() {
    if let Ok(mut guard) = ZEN_CATALOG_CACHE.lock() {
        guard.fetched_at = None;
        guard.ordered_ids.clear();
        guard.by_id.clear();
    }
}

/// Parses OpenCode Zen's `/zen/v1/models` JSON payload into supported chat models,
/// filtering out non-chat modalities (images, videos, embeddings, speech, live,
/// decision/systemone) and keeping free models at the top of the list.
pub(crate) fn parse_opencode_zen_catalog(payload: &Value) -> Vec<OpenCodeZenModelInfo> {
    let Some(data) = payload.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut free_models = Vec::new();
    let mut paid_models = Vec::new();

    for item in data {
        let Some(id) = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };

        // Keep chat models only (skip image/video/embedding/speech/live/decision).
        if let Some(model_type) = item.get("type").and_then(Value::as_str)
            && model_type != "chat"
        {
            continue;
        }

        let Some((protocol, base_url)) = extract_zen_protocol_and_base_url(item) else {
            continue;
        };

        let context_limit = item
            .pointer("/limit/context")
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .filter(|&v| v > 0);

        let is_free = item
            .pointer("/cost/text/input/price")
            .and_then(Value::as_f64)
            .is_some_and(|p| p == 0.0)
            || id.to_ascii_lowercase().ends_with("-free");

        let info = OpenCodeZenModelInfo {
            id: id.to_string(),
            protocol,
            base_url,
            context_limit,
            is_free,
        };
        if is_free {
            free_models.push(info);
        } else {
            paid_models.push(info);
        }
    }

    free_models.extend(paid_models);
    free_models
}

fn extract_zen_protocol_and_base_url(item: &Value) -> Option<(OpenCodeZenProtocol, String)> {
    let api = item.get("api")?.as_object()?;
    let recommended = item.get("recommended_api").and_then(Value::as_str);

    // Prefer `generate-content` when present on Gemini models (Zen lists both
    // `generate-content` and `interactions`, and Mint's Gemini adapter speaks
    // `generateContent` / `streamGenerateContent?alt=sse`).
    let ordered_keys: &[&str] = match recommended {
        Some("chat-completions") => &[
            "chat-completions",
            "responses",
            "messages",
            "generate-content",
        ],
        Some("messages") => &[
            "messages",
            "chat-completions",
            "responses",
            "generate-content",
        ],
        Some("responses") => &[
            "responses",
            "chat-completions",
            "messages",
            "generate-content",
        ],
        Some("interactions") | Some("generate-content") => &[
            "generate-content",
            "chat-completions",
            "messages",
            "responses",
        ],
        _ => &[
            "chat-completions",
            "messages",
            "generate-content",
            "responses",
        ],
    };

    for &key in ordered_keys {
        if let Some(cfg) = api.get(key) {
            let (protocol, default_base) = match key {
                "chat-completions" => (
                    OpenCodeZenProtocol::ChatCompletions,
                    OPENCODE_ZEN_OPENAI_BASE_URL,
                ),
                "messages" => (
                    OpenCodeZenProtocol::Messages,
                    OPENCODE_ZEN_ANTHROPIC_BASE_URL,
                ),
                "generate-content" => (
                    OpenCodeZenProtocol::GenerateContent,
                    OPENCODE_ZEN_GOOGLE_BASE_URL,
                ),
                "responses" => (OpenCodeZenProtocol::Responses, OPENCODE_ZEN_OPENAI_BASE_URL),
                _ => continue,
            };
            let base_url = cfg
                .get("base_url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(default_base)
                .trim_end_matches('/')
                .to_string();
            return Some((protocol, base_url));
        }
    }
    None
}

async fn ensure_route_for_model(api_key: &str, model_id: &str) -> (OpenCodeZenProtocol, String) {
    let bare = normalize_opencode_zen_model_id(model_id);
    let cache_fresh = ZEN_CATALOG_CACHE.lock().ok().is_some_and(|g| {
        g.fetched_at
            .is_some_and(|ts| ts.elapsed() < ZEN_CATALOG_TTL)
    });
    if !cache_fresh {
        let _ = fetch_opencode_zen_models_cached(api_key).await;
    }
    resolve_opencode_zen_route(&bare)
}

pub(super) async fn call_opencode(
    client: &Client,
    config: &MintConfig,
    request: &ChatRequest,
) -> Result<ProviderReply, ChatError> {
    if auth_method_for_provider(config, "opencode") == ProviderAuthMethod::Cli {
        let mut noop = |_event: ChatStreamEvent| {};
        return stream_cli_reply("opencode", config, request, &mut noop).await;
    }
    let api_key = provider_key(&config.opencode_api_key, "OPENCODE_API_KEY");
    required_key("opencode", &api_key)?;
    let model = normalize_opencode_zen_model_id(&config.opencode_model);
    let (protocol, base_url) = ensure_route_for_model(&api_key, &model).await;
    match protocol {
        OpenCodeZenProtocol::ChatCompletions => {
            call_openai_at(
                client, config, &base_url, &api_key, model, "opencode", request,
            )
            .await
        }
        OpenCodeZenProtocol::Messages => {
            call_anthropic_at(client, config, &base_url, &api_key, model, request).await
        }
        OpenCodeZenProtocol::GenerateContent => {
            call_gemini_at(client, config, &base_url, Some(&api_key), model, request).await
        }
        OpenCodeZenProtocol::Responses => {
            call_openai_responses_at(
                client, config, &base_url, &api_key, model, "opencode", request,
            )
            .await
        }
    }
}

pub(super) async fn stream_opencode_reply<F>(
    client: &Client,
    config: &MintConfig,
    request: &ChatRequest,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    if auth_method_for_provider(config, "opencode") == ProviderAuthMethod::Cli {
        return stream_cli_reply("opencode", config, request, on_event).await;
    }
    let api_key = provider_key(&config.opencode_api_key, "OPENCODE_API_KEY");
    required_key("opencode", &api_key)?;
    let model = normalize_opencode_zen_model_id(&config.opencode_model);
    let (protocol, base_url) = ensure_route_for_model(&api_key, &model).await;
    match protocol {
        OpenCodeZenProtocol::ChatCompletions => {
            stream_openai_at(
                client, config, &base_url, &api_key, model, request, on_event,
            )
            .await
        }
        OpenCodeZenProtocol::Messages => {
            stream_anthropic_at(
                client, config, &base_url, &api_key, model, request, on_event,
            )
            .await
        }
        OpenCodeZenProtocol::GenerateContent => {
            stream_gemini_at(
                client,
                config,
                &base_url,
                Some(&api_key),
                model,
                request,
                on_event,
            )
            .await
        }
        OpenCodeZenProtocol::Responses => {
            stream_openai_responses_at(
                client, config, &base_url, &api_key, model, request, on_event,
            )
            .await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_opencode_zen_model_ids() {
        assert_eq!(normalize_opencode_zen_model_id(""), "big-pickle");
        assert_eq!(
            normalize_opencode_zen_model_id("opencode/big-pickle"),
            "big-pickle"
        );
        assert_eq!(
            normalize_opencode_zen_model_id("OPENCODE/deepseek-v4.1-flash-free"),
            "deepseek-v4.1-flash-free"
        );
        assert_eq!(
            normalize_opencode_zen_model_id("claude-opus-4-6"),
            "claude-opus-4-6"
        );
    }

    #[test]
    fn parses_zen_catalog_filters_non_chat_and_orders_free_first() {
        let sample = json!({
            "object": "list",
            "data": [
                {
                    "id": "claude-opus-4-6",
                    "type": "chat",
                    "limit": { "context": 1000000 },
                    "cost": { "text": { "input": { "price": 15 } } },
                    "recommended_api": "messages",
                    "api": {
                        "messages": { "base_url": "https://opencode.ai/inference/anthropic/v1" }
                    }
                },
                {
                    "id": "gpt-5.4",
                    "type": "chat",
                    "limit": { "context": 400000 },
                    "cost": { "text": { "input": { "price": 5 } } },
                    "recommended_api": "responses",
                    "api": {
                        "responses": { "base_url": "https://opencode.ai/inference/openai/v1" }
                    }
                },
                {
                    "id": "gemini-3.5-flash",
                    "type": "chat",
                    "limit": { "context": 1048576 },
                    "cost": { "text": { "input": { "price": 1.5 } } },
                    "recommended_api": "interactions",
                    "api": {
                        "generate-content": { "base_url": "https://opencode.ai/inference/google/v1beta" },
                        "interactions": { "base_url": "https://opencode.ai/inference/google/v1beta" }
                    }
                },
                {
                    "id": "big-pickle",
                    "type": "chat",
                    "limit": { "context": 200000 },
                    "cost": { "text": { "input": { "price": 0 } } },
                    "recommended_api": "chat-completions",
                    "api": {
                        "chat-completions": { "base_url": "https://opencode.ai/inference/openai/v1" }
                    }
                },
                {
                    "id": "jev-1.13",
                    "type": "decision",
                    "recommended_api": "systemone",
                    "api": { "systemone": { "base_url": "https://opencode.ai/inference/systemone/v1" } }
                },
                {
                    "id": "veo-3",
                    "type": "video",
                    "recommended_api": "videos",
                    "api": { "videos": { "base_url": "https://opencode.ai/inference/google/v1beta" } }
                }
            ]
        });

        let parsed = parse_opencode_zen_catalog(&sample);
        assert_eq!(parsed.len(), 4);
        // Free model floated to front.
        assert_eq!(parsed[0].id, "big-pickle");
        assert!(parsed[0].is_free);
        assert_eq!(parsed[0].protocol, OpenCodeZenProtocol::ChatCompletions);
        assert_eq!(parsed[0].context_limit, Some(200_000));

        assert_eq!(parsed[1].id, "claude-opus-4-6");
        assert_eq!(parsed[1].protocol, OpenCodeZenProtocol::Messages);
        assert_eq!(parsed[2].id, "gpt-5.4");
        assert_eq!(parsed[2].protocol, OpenCodeZenProtocol::Responses);
        assert_eq!(parsed[3].id, "gemini-3.5-flash");
        assert_eq!(parsed[3].protocol, OpenCodeZenProtocol::GenerateContent);
    }

    #[test]
    fn infers_zen_routes_offline_by_model_family() {
        assert_eq!(
            infer_opencode_zen_route("big-pickle").0,
            OpenCodeZenProtocol::ChatCompletions
        );
        assert_eq!(
            infer_opencode_zen_route("claude-sonnet-4-5").0,
            OpenCodeZenProtocol::Messages
        );
        assert_eq!(
            infer_opencode_zen_route("gemini-3.5-flash").0,
            OpenCodeZenProtocol::GenerateContent
        );
        assert_eq!(
            infer_opencode_zen_route("gpt-5.4").0,
            OpenCodeZenProtocol::Responses
        );
    }
}
