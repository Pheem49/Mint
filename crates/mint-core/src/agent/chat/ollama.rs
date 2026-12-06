use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use reqwest::Client;
use serde_json::{Value, json};

use super::streaming::{StreamFormat, collect_stream_reply};
use super::{
    ProviderReply, decode_tool_arguments, effective_system_instruction, effective_temperature,
    effective_thinking, extract_think_tag, split_data_uri,
};
use crate::{
    ChatError, ChatMessage, ChatRequest, ChatRole, ChatStreamEvent, ContentBlock, MintConfig,
    ToolCall,
};

/// Metadata inspected from a locally installed Ollama model manifest (`~/.ollama/models/manifests`)
/// and its referenced layer blobs, or inferred from the model tag when manifests aren't accessible.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OllamaModelMetadata {
    /// True if the model's Ollama manifest contains an explicit `application/vnd.ollama.image.system`
    /// layer (i.e. a custom `SYSTEM` block defined in its `Modelfile`).
    pub has_custom_system: bool,
    /// `PARAMETER num_ctx` defined in the model's `Modelfile`, if any.
    pub modelfile_num_ctx: Option<usize>,
    /// `PARAMETER temperature` defined in the model's `Modelfile`, if any.
    pub modelfile_temperature: Option<f64>,
    /// Approximate parameter count in millions (e.g. `268` for `270m`, `1900` for `1.9B`).
    pub parameter_size_millions: Option<u64>,
}

impl OllamaModelMetadata {
    /// Returns true if the model has fewer than 1.5B parameters (`< 1500` million).
    pub fn is_small_model(&self) -> bool {
        self.parameter_size_millions
            .is_some_and(|m| m > 0 && m < 1500)
    }
}

pub fn parse_parameter_size_millions(text: &str) -> Option<u64> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    // Check tokens separated by ':', '-', '_', '/', or whitespace, plus the whole string
    for token in std::iter::once(lower.as_str())
        .chain(lower.split(|c: char| matches!(c, ':' | '-' | '_' | '/' | ' ')))
    {
        let token = token.trim();
        if let Some(num_str) = token.strip_suffix('m')
            && let Ok(val) = num_str.parse::<f64>()
            && val >= 10.0
            && val <= 9999.0
        {
            return Some(val.round() as u64);
        }
        if let Some(num_str) = token.strip_suffix('b')
            && let Ok(val) = num_str.parse::<f64>()
            && val > 0.0
            && val <= 2000.0
        {
            return Some((val * 1000.0).round() as u64);
        }
    }
    None
}

fn ollama_models_root() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("OLLAMA_MODELS") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".ollama").join("models"))
}

fn resolve_manifest_path(models_root: &Path, model: &str) -> Option<PathBuf> {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (name_part, tag_part) = match trimmed.split_once(':') {
        Some((n, t)) if !t.is_empty() => (n, t),
        _ => (trimmed, "latest"),
    };
    let manifests_base = models_root.join("manifests");
    // Handle `registry/namespace/model`, `namespace/model`, or `model` (defaults to `registry.ollama.ai/library/<model>`)
    let segments: Vec<&str> = name_part.split('/').filter(|s| !s.is_empty()).collect();
    let rel_path = match segments.as_slice() {
        [single] => manifests_base
            .join("registry.ollama.ai")
            .join("library")
            .join(single)
            .join(tag_part),
        [ns, repo] => manifests_base
            .join("registry.ollama.ai")
            .join(ns)
            .join(repo)
            .join(tag_part),
        [reg, ns, repo, ..] => manifests_base.join(reg).join(ns).join(repo).join(tag_part),
        [] => return None,
    };
    rel_path.is_file().then_some(rel_path)
}

fn read_blob(models_root: &Path, digest: &str) -> Option<String> {
    let filename = digest.trim().replace(':', "-");
    if filename.is_empty() {
        return None;
    }
    let path = models_root.join("blobs").join(filename);
    std::fs::read_to_string(path).ok()
}

pub fn inspect_ollama_modelfile_in(models_root: &Path, model: &str) -> OllamaModelMetadata {
    let mut meta = OllamaModelMetadata {
        parameter_size_millions: parse_parameter_size_millions(model),
        ..Default::default()
    };

    let Some(manifest_path) = resolve_manifest_path(models_root, model) else {
        return meta;
    };
    let Ok(manifest_raw) = std::fs::read_to_string(&manifest_path) else {
        return meta;
    };
    let Ok(manifest) = serde_json::from_str::<Value>(&manifest_raw) else {
        return meta;
    };

    if let Some(cfg_digest) = manifest["config"]["digest"].as_str()
        && let Some(cfg_raw) = read_blob(models_root, cfg_digest)
        && let Ok(cfg_json) = serde_json::from_str::<Value>(&cfg_raw)
        && let Some(model_type) = cfg_json["model_type"].as_str()
        && let Some(millions) = parse_parameter_size_millions(model_type)
    {
        meta.parameter_size_millions = Some(millions);
    }

    if let Some(layers) = manifest["layers"].as_array() {
        for layer in layers {
            let media_type = layer["mediaType"].as_str().unwrap_or_default();
            let digest = layer["digest"].as_str().unwrap_or_default();
            match media_type {
                "application/vnd.ollama.image.system" => {
                    if let Some(sys_text) = read_blob(models_root, digest) {
                        if !sys_text.trim().is_empty() {
                            meta.has_custom_system = true;
                        }
                    } else if layer["size"].as_u64().unwrap_or(0) > 0 {
                        meta.has_custom_system = true;
                    }
                }
                "application/vnd.ollama.image.params" => {
                    if let Some(params_raw) = read_blob(models_root, digest)
                        && let Ok(params_json) = serde_json::from_str::<Value>(&params_raw)
                    {
                        if let Some(n_ctx) = params_json["num_ctx"].as_u64()
                            && n_ctx > 0
                        {
                            meta.modelfile_num_ctx = Some(n_ctx as usize);
                        }
                        if let Some(temp) = params_json["temperature"].as_f64() {
                            meta.modelfile_temperature = Some(temp);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    meta
}

pub fn inspect_ollama_modelfile(model: &str) -> OllamaModelMetadata {
    type CacheKey = (PathBuf, String);
    type CacheVal = (Option<SystemTime>, OllamaModelMetadata);
    static CACHE: OnceLock<Mutex<HashMap<CacheKey, CacheVal>>> = OnceLock::new();

    let Some(root) = ollama_models_root() else {
        return OllamaModelMetadata {
            parameter_size_millions: parse_parameter_size_millions(model),
            ..Default::default()
        };
    };

    let mtime = resolve_manifest_path(&root, model)
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok());

    let key = (root.clone(), model.trim().to_string());
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some((cached_mtime, cached_meta)) = guard.get(&key)
        && *cached_mtime == mtime
    {
        return cached_meta.clone();
    }

    let computed = inspect_ollama_modelfile_in(&root, model);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, (mtime, computed.clone()));
    }
    computed
}

fn build_ollama_options(
    config: &MintConfig,
    request: &ChatRequest,
    model: &str,
    meta: &OllamaModelMetadata,
) -> Value {
    let default_num_ctx = 32_768usize;
    let num_ctx = if let Some(mf_ctx) = meta.modelfile_num_ctx {
        // Respect Modelfile num_ctx unless user explicitly changed ollama_num_ctx away from the 32K default
        if config.ollama_num_ctx != default_num_ctx && config.ollama_num_ctx > 0 {
            config.ollama_num_ctx
        } else {
            mf_ctx
        }
    } else if meta.is_small_model() && config.ollama_num_ctx == default_num_ctx {
        4096
    } else {
        config.ollama_num_ctx
    };

    let has_explicit_temp = request.temperature.is_some()
        || config.temperature.is_some()
        || config
            .model_temperatures
            .keys()
            .any(|k| k.eq_ignore_ascii_case(model.trim()));
    let temp = if has_explicit_temp {
        effective_temperature(config, request)
    } else if let Some(mf_temp) = meta.modelfile_temperature {
        mf_temp
    } else {
        effective_temperature(config, request)
    };

    let num_predict = if let Some(max_tok) = request.max_tokens {
        max_tok as usize
    } else if meta.is_small_model() {
        num_ctx.min(1024)
    } else {
        num_ctx.min(8192)
    };

    json!({
        "num_ctx": num_ctx,
        "temperature": temp,
        "num_predict": num_predict,
    })
}

pub(super) async fn call_ollama(
    client: &Client,
    config: &MintConfig,
    request: &ChatRequest,
) -> Result<ProviderReply, ChatError> {
    let host = if config.ollama_host.trim().is_empty() {
        "http://localhost:11434"
    } else {
        config.ollama_host.trim_end_matches('/')
    };
    let model = config.ollama_model.clone();
    let meta = inspect_ollama_modelfile(&model);
    let body = build_ollama_payload(config, request, &model, &meta, false)?;
    let response: Value = client
        .post(format!("{host}/api/chat"))
        .json(&body)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    parse_ollama_reply(model, &response)
}

pub(super) async fn stream_ollama_reply<F>(
    client: &Client,
    config: &MintConfig,
    request: &ChatRequest,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let host = if config.ollama_host.trim().is_empty() {
        "http://localhost:11434"
    } else {
        config.ollama_host.trim_end_matches('/')
    };
    let model = config.ollama_model.clone();
    let response = client
        .post(format!("{host}/api/chat"))
        .json(&ollama_stream_payload(config, request, &model)?)
        .send()
        .await?
        .error_for_status()?;
    collect_stream_reply(response, StreamFormat::Ollama, model, on_event).await
}

pub(super) fn ollama_stream_payload(
    config: &MintConfig,
    request: &ChatRequest,
    model: &str,
) -> Result<Value, ChatError> {
    let meta = inspect_ollama_modelfile(model);
    ollama_stream_payload_with_meta(config, request, model, &meta)
}

pub(super) fn ollama_stream_payload_with_meta(
    config: &MintConfig,
    request: &ChatRequest,
    model: &str,
    meta: &OllamaModelMetadata,
) -> Result<Value, ChatError> {
    build_ollama_payload(config, request, model, meta, true)
}

fn build_ollama_payload(
    config: &MintConfig,
    request: &ChatRequest,
    model: &str,
    meta: &OllamaModelMetadata,
    stream: bool,
) -> Result<Value, ChatError> {
    let system_instruction = effective_system_instruction(config, request, "ollama", model);
    let native = request.messages.is_some()
        && (request.tools.is_none()
            || config.tool_calling_mode() == crate::config::ToolCallingMode::Native);
    let mut payload = if native {
        let mut value = json!({
            "model": model,
            "stream": stream,
            "messages": ollama_request_messages(request, &system_instruction),
        });
        if let Some(tools) = &request.tools {
            value["tools"] = json!(
                tools
                    .iter()
                    .map(|tool| json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters,
                        }
                    }))
                    .collect::<Vec<_>>()
            );
        }
        value
    } else {
        let mut user = json!({ "role": "user", "content": request.message });
        if let Some(images) = ollama_images(request) {
            user["images"] = json!(images);
        }
        let mut messages = Vec::with_capacity(2);
        if !system_instruction.trim().is_empty() {
            messages.push(json!({ "role": "system", "content": system_instruction }));
        }
        messages.push(user);
        json!({
            "model": model,
            "stream": stream,
            "messages": messages,
        })
    };
    payload["options"] = build_ollama_options(config, request, model, meta);
    payload["keep_alive"] = json!("15m");
    let (thinking_enabled, _) = effective_thinking(config, request, model);
    if MintConfig::has_native_thinking_api("ollama", model) {
        payload["think"] = json!(thinking_enabled);
    }
    Ok(payload)
}

pub(super) fn ollama_request_messages(
    request: &ChatRequest,
    system_instruction: &str,
) -> Vec<Value> {
    let history = request.messages.as_deref().unwrap_or(&[]);
    let mut result = ollama_native_messages(history);
    if !system_instruction.trim().is_empty() && !history.iter().any(|m| m.role == ChatRole::System)
    {
        result.insert(0, json!({"role":"system","content":system_instruction}));
    }
    result
}

pub(super) fn ollama_native_messages(messages: &[ChatMessage]) -> Vec<Value> {
    let mut result = Vec::new();
    for message in messages {
        match message.role {
            ChatRole::System => {
                result.push(json!({ "role": "system", "content": super::message_text(message) }));
            }
            ChatRole::User => {
                let mut entry = json!({ "role": "user", "content": super::message_text(message) });
                let images: Vec<String> = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Image { data_uri } => split_data_uri(data_uri, "image/")
                            .ok()
                            .map(|(_, data)| data),
                        _ => None,
                    })
                    .collect();
                if !images.is_empty() {
                    entry["images"] = json!(images);
                }
                result.push(entry);
            }
            ChatRole::Assistant => {
                let text = super::message_text(message);
                let tool_calls: Vec<Value> = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::ToolUse { name, input, .. } => {
                            Some(json!({ "function": { "name": name, "arguments": input } }))
                        }
                        _ => None,
                    })
                    .collect();
                let mut entry = json!({ "role": "assistant", "content": text });
                if !tool_calls.is_empty() {
                    entry["tool_calls"] = json!(tool_calls);
                }
                result.push(entry);
            }
            ChatRole::Tool => {
                let mut pending_images: Vec<String> = Vec::new();
                for block in &message.content {
                    match block {
                        ContentBlock::ToolResult { content, .. } => {
                            result.push(json!({ "role": "tool", "content": content }));
                        }
                        ContentBlock::Image { data_uri } => {
                            if let Ok((_, data)) = split_data_uri(data_uri, "image/") {
                                pending_images.push(data);
                            }
                        }
                        _ => {}
                    }
                }
                if !pending_images.is_empty() {
                    result.push(json!({
                        "role": "user",
                        "content": "",
                        "images": pending_images,
                    }));
                }
            }
        }
    }
    result
}

pub(super) fn parse_ollama_reply(
    model: String,
    response: &Value,
) -> Result<ProviderReply, ChatError> {
    let message = &response["message"];
    let raw_text = message["content"].as_str().unwrap_or_default().to_string();
    let direct_thought = message["thinking"]
        .as_str()
        .or_else(|| message["reasoning_content"].as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let (thought, text) = if direct_thought.is_none() {
        extract_think_tag(&raw_text)
    } else {
        (direct_thought, raw_text)
    };

    let tool_calls: Vec<ToolCall> = message["tool_calls"]
        .as_array()
        .map(|calls| {
            calls
                .iter()
                .enumerate()
                .filter_map(|(index, call)| {
                    let name = call["function"]["name"].as_str()?.to_string();
                    let arguments = &call["function"]["arguments"];
                    let input = decode_tool_arguments(arguments);
                    let id = call["id"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("call_{index}"));
                    Some(ToolCall {
                        id,
                        name,
                        input,
                        thought_signature: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    if text.is_empty() && tool_calls.is_empty() {
        if let Some(th) = &thought {
            return Ok(ProviderReply {
                model,
                text: th.clone(),
                thought: Some(th.clone()),
                thinking_blocks: None,
                tool_calls: None,
                stop_reason: None,
                input_tokens: response["prompt_eval_count"].as_u64().map(|n| n as u32),
                output_tokens: response["eval_count"].as_u64().map(|n| n as u32),
                cached_tokens: None,
                thinking_tokens: None,
            });
        }
        return Err(ChatError::MissingResponseText);
    }
    Ok(ProviderReply {
        model,
        text,
        thought,
        thinking_blocks: None,
        tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
        stop_reason: None,
        input_tokens: response["prompt_eval_count"].as_u64().map(|n| n as u32),
        output_tokens: response["eval_count"].as_u64().map(|n| n as u32),
        cached_tokens: None,
        thinking_tokens: None,
    })
}

pub(super) fn ollama_images(request: &ChatRequest) -> Option<Vec<String>> {
    let images = request.image_data_uri.as_deref()?;
    let mut result = Vec::new();
    for img in images.split_whitespace() {
        if let Ok((_, data)) = split_data_uri(img, "image/") {
            result.push(data);
        }
    }
    (!result.is_empty()).then_some(result)
}
