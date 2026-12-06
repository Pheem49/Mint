use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{Value, json};

use super::cli_bridge::stream_cli_reply;
use super::streaming::{StreamFormat, collect_stream_reply};
use super::{
    ProviderReply, effective_system_instruction, effective_temperature, effective_thinking,
    extract_think_tag, provider_key, required_key, split_data_uri, wants_agent_json,
};
use crate::provider_auth::{ProviderAuthMethod, auth_method_for_provider, send_with_oauth_retry};
use crate::{
    ChatError, ChatMessage, ChatRequest, ChatRole, ChatStreamEvent, ContentBlock, MintConfig,
    ToolCall,
};

const OPENAI_CODEX_RESPONSES_URL: &str = "https://chatgpt.com/backend-api/codex/responses";

pub(super) async fn call_openai(
    client: &Client,
    config: &MintConfig,
    request: &ChatRequest,
) -> Result<ProviderReply, ChatError> {
    if config.ai_provider == "openai" {
        match auth_method_for_provider(config, "openai") {
            ProviderAuthMethod::OAuth => {
                let mut noop = |_event: ChatStreamEvent| {};
                return stream_openai_codex_oauth(client, config, request, &mut noop).await;
            }
            ProviderAuthMethod::Cli => {
                let mut noop = |_event: ChatStreamEvent| {};
                return stream_cli_reply("openai", config, request, &mut noop).await;
            }
            ProviderAuthMethod::ApiKey => {}
        }
    }
    let local = config.ai_provider == "local_openai";
    let openrouter = config.ai_provider == "openrouter";
    let deepseek = config.ai_provider == "deepseek";
    let api_key = if openrouter {
        provider_key(&config.openrouter_api_key, "OPENROUTER_API_KEY")
    } else if deepseek {
        provider_key(&config.deepseek_api_key, "DEEPSEEK_API_KEY")
    } else {
        provider_key(&config.openai_api_key, "OPENAI_API_KEY")
    };
    if openrouter {
        required_key("openrouter", &api_key)?;
    } else if deepseek {
        required_key("deepseek", &api_key)?;
    } else if !local {
        required_key("openai", &api_key)?;
    }
    let base_url = if openrouter {
        "https://openrouter.ai/api/v1"
    } else if deepseek {
        "https://api.deepseek.com"
    } else if local {
        config.local_api_base_url.trim_end_matches('/')
    } else {
        "https://api.openai.com/v1"
    };
    let model = if openrouter {
        config.openrouter_model.clone()
    } else if deepseek {
        config.deepseek_model.clone()
    } else if local {
        config.local_model_name.clone()
    } else {
        config.openai_model.clone()
    };
    let response: Value = send_openai_style_request(
        client
            .post(format!("{base_url}/chat/completions"))
            .bearer_auth(if local { "not-needed" } else { &api_key })
            .json(&openai_chat_payload(config, &model, request, false)?),
        &config.ai_provider,
    )
    .await?;
    parse_openai_style_reply(model, &response)
}

pub(super) async fn stream_openai_reply<F>(
    client: &Client,
    config: &MintConfig,
    request: &ChatRequest,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    if config.ai_provider == "openai" {
        match auth_method_for_provider(config, "openai") {
            ProviderAuthMethod::OAuth => {
                return stream_openai_codex_oauth(client, config, request, on_event).await;
            }
            ProviderAuthMethod::Cli => {
                return stream_cli_reply("openai", config, request, on_event).await;
            }
            ProviderAuthMethod::ApiKey => {}
        }
    }
    let local = config.ai_provider == "local_openai";
    let openrouter = config.ai_provider == "openrouter";
    let deepseek = config.ai_provider == "deepseek";
    let api_key = if openrouter {
        provider_key(&config.openrouter_api_key, "OPENROUTER_API_KEY")
    } else if deepseek {
        provider_key(&config.deepseek_api_key, "DEEPSEEK_API_KEY")
    } else {
        provider_key(&config.openai_api_key, "OPENAI_API_KEY")
    };
    if openrouter {
        required_key("openrouter", &api_key)?;
    } else if deepseek {
        required_key("deepseek", &api_key)?;
    } else if !local {
        required_key("openai", &api_key)?;
    }
    let base_url = if openrouter {
        "https://openrouter.ai/api/v1"
    } else if deepseek {
        "https://api.deepseek.com"
    } else if local {
        config.local_api_base_url.trim_end_matches('/')
    } else {
        "https://api.openai.com/v1"
    };
    let model = if openrouter {
        config.openrouter_model.clone()
    } else if deepseek {
        config.deepseek_model.clone()
    } else if local {
        config.local_model_name.clone()
    } else {
        config.openai_model.clone()
    };
    let response = client
        .post(format!("{base_url}/chat/completions"))
        .bearer_auth(if local { "not-needed" } else { &api_key })
        .json(&openai_chat_payload(config, &model, request, true)?)
        .send()
        .await?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(ChatError::Api(format!("HTTP {status}: {body}")));
    }
    collect_stream_reply(response, StreamFormat::OpenAi, model, on_event).await
}

pub(super) async fn send_openai_style_request(
    request: reqwest::RequestBuilder,
    provider: &str,
) -> Result<Value, ChatError> {
    let response = request.send().await.map_err(|e| {
        if e.is_connect() {
            ChatError::NetworkUnavailable
        } else {
            ChatError::Request(e)
        }
    })?;
    if response.status() == reqwest::StatusCode::PAYMENT_REQUIRED {
        return Err(ChatError::InsufficientBalance(provider.to_string()));
    }
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(ChatError::Api(format!("HTTP {status}: {body}")));
    }
    Ok(response.json().await?)
}

pub(super) fn decode_tool_arguments(arguments: &Value) -> Value {
    match arguments.as_str() {
        Some(raw) => sanitize_and_parse_tool_arguments(raw).unwrap_or_else(|| arguments.clone()),
        None => arguments.clone(),
    }
}

pub(super) fn sanitize_and_parse_tool_arguments(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return Some(val);
    }

    // 1. Strip markdown code fences if wrapped in ```json ... ```
    let without_fences = if let Some(stripped) = trimmed.strip_prefix("```json") {
        stripped.strip_suffix("```").unwrap_or(stripped).trim()
    } else if let Some(stripped) = trimmed.strip_prefix("```") {
        stripped.strip_suffix("```").unwrap_or(stripped).trim()
    } else {
        trimmed
    };
    if let Ok(val) = serde_json::from_str::<Value>(without_fences) {
        return Some(val);
    }

    // 2. Strip known special tokens (DeepSeek DSML markers, thinking tags, end of sentence markers)
    let cleaned = without_fences
        .replace("</｜｜DSML｜｜", "")
        .replace("<｜｜DSML｜｜", "")
        .replace("<｜end of sentence｜>", "")
        .replace("</think>", "")
        .replace("<think>", "");
    if let Ok(val) = serde_json::from_str::<Value>(cleaned.trim()) {
        return Some(val);
    }

    // 3. Fallback: extract substring between first '{' and last '}'
    if let Some(start) = cleaned.find('{')
        && let Some(end) = cleaned.rfind('}')
        && start < end
    {
        let candidate = &cleaned[start..=end];
        if let Ok(val) = serde_json::from_str::<Value>(candidate) {
            return Some(val);
        }
        // 4. Handle trailing commas before closing braces/brackets
        let stripped_commas = strip_json_trailing_commas(candidate);
        if let Ok(val) = serde_json::from_str::<Value>(&stripped_commas) {
            return Some(val);
        }
    }

    None
}

pub(super) fn strip_json_trailing_commas(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_string = false;
    let mut escape = false;
    let chars: Vec<char> = input.chars().collect();
    let len = chars.len();

    let mut i = 0;
    while i < len {
        let c = chars[i];
        if in_string {
            out.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == ',' {
            let mut j = i + 1;
            while j < len && chars[j].is_whitespace() {
                j += 1;
            }
            if j < len && (chars[j] == '}' || chars[j] == ']') {
                // Skip the trailing comma
            } else {
                out.push(c);
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

pub(crate) fn openai_cached_tokens(usage: &Value) -> Option<u32> {
    usage["prompt_tokens_details"]["cached_tokens"]
        .as_u64()
        .or_else(|| usage["input_tokens_details"]["cached_tokens"].as_u64())
        .or_else(|| usage["prompt_cache_hit_tokens"].as_u64())
        .map(|n| n.min(u32::MAX as u64) as u32)
}

pub(crate) fn openai_thinking_tokens(usage: &Value) -> Option<u32> {
    usage["completion_tokens_details"]["reasoning_tokens"]
        .as_u64()
        .or_else(|| usage["output_tokens_details"]["reasoning_tokens"].as_u64())
        .or_else(|| usage["reasoning_tokens"].as_u64())
        .map(|n| n.min(u32::MAX as u64) as u32)
}

pub(super) fn parse_openai_style_reply(
    model: String,
    response: &Value,
) -> Result<ProviderReply, ChatError> {
    let message = &response["choices"][0]["message"];
    let raw_text = message["content"].as_str().unwrap_or_default().to_string();
    let direct_thought = message["reasoning_content"]
        .as_str()
        .or_else(|| message["reasoning"].as_str())
        .or_else(|| message["thought"].as_str())
        .or_else(|| message["thinking"].as_str())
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
                .filter_map(|call| {
                    let name = call["function"]["name"].as_str()?.to_string();
                    let input = decode_tool_arguments(&call["function"]["arguments"]);
                    Some(ToolCall {
                        id: call["id"].as_str().unwrap_or_default().to_string(),
                        name,
                        input,
                        thought_signature: None,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let thinking_blocks = thought.as_ref().map(|t| {
        vec![ContentBlock::Thinking {
            thinking: t.clone(),
            signature: None,
        }]
    });
    if text.is_empty() && tool_calls.is_empty() {
        if let Some(th) = &thought {
            return Ok(ProviderReply {
                model,
                text: th.clone(),
                thought: Some(th.clone()),
                thinking_blocks,
                tool_calls: None,
                stop_reason: response["choices"][0]["finish_reason"]
                    .as_str()
                    .map(str::to_owned),
                input_tokens: response["usage"]["prompt_tokens"]
                    .as_u64()
                    .map(|n| n as u32),
                output_tokens: response["usage"]["completion_tokens"]
                    .as_u64()
                    .map(|n| n as u32),
                cached_tokens: openai_cached_tokens(&response["usage"]),
                thinking_tokens: openai_thinking_tokens(&response["usage"]),
            });
        }
        return Err(ChatError::MissingResponseText);
    }
    Ok(ProviderReply {
        model,
        text,
        thought,
        thinking_blocks,
        tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
        stop_reason: response["choices"][0]["finish_reason"]
            .as_str()
            .map(str::to_owned),
        input_tokens: response["usage"]["prompt_tokens"]
            .as_u64()
            .map(|n| n as u32),
        output_tokens: response["usage"]["completion_tokens"]
            .as_u64()
            .map(|n| n as u32),
        cached_tokens: openai_cached_tokens(&response["usage"]),
        thinking_tokens: openai_thinking_tokens(&response["usage"]),
    })
}

pub(super) fn openai_chat_payload(
    config: &MintConfig,
    model: &str,
    request: &ChatRequest,
    stream: bool,
) -> Result<Value, ChatError> {
    let provider = config.ai_provider.trim().to_ascii_lowercase();
    let effective_sys = effective_system_instruction(config, request, &provider, model);
    let messages = if let Some(messages) = &request.messages {
        let mut built = Vec::new();
        if !effective_sys.is_empty() && !messages.iter().any(|m| m.role == ChatRole::System) {
            built.push(json!({ "role": "system", "content": effective_sys }));
        }
        built.extend(openai_native_messages(messages)?);
        built
    } else {
        vec![
            json!({ "role": "system", "content": effective_sys }),
            json!({
                "role": "user",
                "content": openai_message_content(
                    &request.message,
                    request.image_data_uri.as_deref(),
                    request.audio_data_uri.as_deref(),
                )?,
            }),
        ]
    };
    let max_tokens = if let Some(explicit) = request.max_tokens {
        explicit
    } else {
        let is_groq = config
            .resolve_custom_provider(&config.ai_provider)
            .map(|cp| cp.base_url.contains("groq.com"))
            .unwrap_or(false);
        if is_groq {
            if request.tools.is_some() { 2048 } else { 4096 }
        } else {
            8192
        }
    };
    let mut payload = json!({
        "model": model,
        "stream": stream,
        "messages": messages,
        "max_tokens": max_tokens,
    });
    if stream {
        payload["stream_options"] = json!({ "include_usage": true });
    }
    if provider == "local_openai" {
        payload["cache_prompt"] = json!(true);
    } else if provider == "openai"
        && let Some(chat_id) = request
            .chat_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        payload["prompt_cache_key"] = json!(format!("mint:{chat_id}"));
    }
    let clean_model = model
        .trim()
        .to_ascii_lowercase()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();
    let is_openai_reasoning = clean_model.starts_with("o1")
        || clean_model.starts_with("o3")
        || clean_model.starts_with("o4")
        || clean_model.starts_with("gpt-5");
    let is_deepseek_native =
        provider == "deepseek" && MintConfig::has_native_thinking_api("deepseek", model);
    let is_openrouter_native =
        provider == "openrouter" && MintConfig::has_native_thinking_api("openrouter", model);

    let (thinking_enabled, thinking_effort) = effective_thinking(config, request, model);
    if is_deepseek_native {
        if thinking_enabled {
            let effort_str = match thinking_effort.as_str() {
                "low" => "low",
                "medium" => "medium",
                "high" => "high",
                "extra_high" => "max",
                _ => "high",
            };
            payload["reasoning_effort"] = json!(effort_str);
            payload["thinking"] = json!({ "type": "enabled" });
        } else {
            payload["reasoning_effort"] = json!("none");
            payload["thinking"] = json!({ "type": "disabled" });
            payload["temperature"] = json!(effective_temperature(config, request));
        }
    } else if is_openrouter_native {
        if thinking_enabled {
            let effort_str = match thinking_effort.as_str() {
                "low" => "low",
                "medium" => "medium",
                "high" => "high",
                "extra_high" => "xhigh",
                _ => "medium",
            };
            payload["reasoning"] = json!({ "effort": effort_str });
        } else {
            payload["reasoning"] = json!({ "exclude": true });
        }
        if !is_openai_reasoning {
            payload["temperature"] = json!(effective_temperature(config, request));
        }
    } else if is_openai_reasoning {
        if thinking_enabled {
            let effort_str = match thinking_effort.as_str() {
                "low" => "low",
                "medium" => "medium",
                "high" | "extra_high" => "high",
                _ => "medium",
            };
            payload["reasoning_effort"] = json!(effort_str);
        } else {
            payload["reasoning_effort"] = json!("low");
        }
    } else {
        payload["temperature"] = json!(effective_temperature(config, request));
    }
    if wants_agent_json(request) {
        payload["response_format"] = json!({ "type": "json_object" });
    }
    if let Some(tools) = &request.tools {
        payload["tools"] = json!(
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
    Ok(payload)
}

pub(super) fn openai_native_messages(messages: &[ChatMessage]) -> Result<Vec<Value>, ChatError> {
    let mut result = Vec::new();
    for message in messages {
        match message.role {
            ChatRole::System => {
                result.push(json!({ "role": "system", "content": super::message_text(message) }));
            }
            ChatRole::User => {
                result.push(json!({ "role": "user", "content": openai_user_content(message)? }));
            }
            ChatRole::Assistant => {
                let text = super::message_text(message);
                let reasoning: String = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Thinking { thinking, .. } => Some(thinking.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let tool_calls: Vec<Value> = message
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::ToolUse {
                            id, name, input, ..
                        } => Some(json!({
                            "id": id,
                            "type": "function",
                            "function": { "name": name, "arguments": input.to_string() }
                        })),
                        _ => None,
                    })
                    .collect();
                let mut entry = json!({ "role": "assistant" });
                entry["content"] = if text.is_empty() {
                    Value::Null
                } else {
                    json!(text)
                };
                if !tool_calls.is_empty() {
                    entry["tool_calls"] = json!(tool_calls);
                    entry["reasoning_content"] = json!(reasoning);
                } else if !reasoning.is_empty() {
                    entry["reasoning_content"] = json!(reasoning);
                }
                result.push(entry);
            }
            ChatRole::Tool => {
                let mut pending_images: Vec<&str> = Vec::new();
                for block in &message.content {
                    match block {
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            ..
                        } => {
                            result.push(json!({
                                "role": "tool",
                                "tool_call_id": tool_use_id,
                                "content": content,
                            }));
                        }
                        ContentBlock::Image { data_uri } => pending_images.push(data_uri),
                        _ => {}
                    }
                }
                if !pending_images.is_empty() {
                    let parts: Vec<Value> = pending_images
                        .iter()
                        .map(|data_uri| {
                            json!({ "type": "image_url", "image_url": { "url": data_uri } })
                        })
                        .collect();
                    result.push(json!({ "role": "user", "content": parts }));
                }
            }
        }
    }
    Ok(result)
}

pub(super) fn openai_message_content(
    text: &str,
    image_data_uri: Option<&str>,
    audio_data_uri: Option<&str>,
) -> Result<Value, ChatError> {
    if image_data_uri.is_none() && audio_data_uri.is_none() {
        return Ok(json!(text));
    }
    let mut parts = vec![json!({ "type": "text", "text": text })];
    for img in image_data_uri.into_iter().flat_map(str::split_whitespace) {
        parts.push(json!({ "type": "image_url", "image_url": { "url": img } }));
    }
    for aud in audio_data_uri.into_iter().flat_map(str::split_whitespace) {
        parts.push(openai_audio_part(aud)?);
    }
    Ok(json!(parts))
}

pub(super) fn openai_user_content(message: &ChatMessage) -> Result<Value, ChatError> {
    if let [ContentBlock::Text { text }] = message.content.as_slice() {
        return Ok(json!(text));
    }
    let parts: Vec<Value> = message
        .content
        .iter()
        .map(|block| -> Result<Value, ChatError> {
            Ok(match block {
                ContentBlock::Text { text } => json!({ "type": "text", "text": text }),
                ContentBlock::Image { data_uri } => {
                    json!({ "type": "image_url", "image_url": { "url": data_uri } })
                }
                ContentBlock::Audio { data_uri } => openai_audio_part(data_uri)?,
                ContentBlock::Thinking { .. }
                | ContentBlock::RedactedThinking { .. }
                | ContentBlock::ToolUse { .. }
                | ContentBlock::ToolResult { .. }
                | ContentBlock::Video { .. } => Value::Null,
            })
        })
        .filter_map(|part| match part {
            Ok(Value::Null) => None,
            other => Some(other),
        })
        .collect::<Result<_, _>>()?;
    Ok(json!(parts))
}

pub(super) fn openai_audio_part(data_uri: &str) -> Result<Value, ChatError> {
    let (mime_type, data) = split_data_uri(data_uri, "audio/")?;
    Ok(json!({
        "type": "input_audio",
        "input_audio": { "data": data, "format": openai_audio_format(&mime_type) }
    }))
}

pub(super) fn openai_audio_format(mime_type: &str) -> &'static str {
    if mime_type.contains("wav") {
        "wav"
    } else {
        "mp3"
    }
}

/// Calls OpenAI's ChatGPT Codex Responses endpoint using an OAuth subscription token
/// (`https://chatgpt.com/backend-api/codex/responses`), streaming SSE events into
/// Mint's standard [`ChatStreamEvent`] + [`ProviderReply`] seam.
async fn stream_openai_codex_oauth<F>(
    client: &Client,
    config: &MintConfig,
    request: &ChatRequest,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let model = if config.openai_model.trim().is_empty() {
        "gpt-5.3-codex".to_string()
    } else {
        config.openai_model.clone()
    };

    let payload = codex_responses_payload(config, &model, request);

    let (response, _record) = send_with_oauth_retry(client, "openai", |record| {
        let mut req_builder = client
            .post(OPENAI_CODEX_RESPONSES_URL)
            .bearer_auth(&record.access_token)
            .header("OpenAI-Beta", "responses=experimental")
            .header("originator", "mint_agent")
            .header("Accept", "text/event-stream")
            .json(&payload);

        if let Some(account_id) = record
            .account_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            req_builder = req_builder.header("chatgpt-account-id", account_id);
        }
        req_builder
    })
    .await
    .map_err(|e| match e {
        crate::provider_auth::ProviderAuthError::Http(err) if err.is_connect() => {
            ChatError::NetworkUnavailable
        }
        crate::provider_auth::ProviderAuthError::Http(err) => ChatError::Request(err),
        other => ChatError::Api(other.to_string()),
    })?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(ChatError::Api(format!(
            "ChatGPT Codex OAuth request failed (HTTP {status}): {body}"
        )));
    }

    let mut text = String::new();
    let mut thought = String::new();
    let mut tool_calls: Vec<ToolCall> = Vec::new();
    let mut input_tokens: Option<u32> = None;
    let mut output_tokens: Option<u32> = None;
    let mut cached_tokens: Option<u32> = None;
    let mut thinking_tokens: Option<u32> = None;
    let mut stop_reason: Option<String> = None;

    let mut buffer = String::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        buffer.push_str(&String::from_utf8_lossy(&bytes));
        while let Some(pos) = buffer.find('\n') {
            let line = buffer[..pos].trim_end_matches('\r').to_string();
            buffer.drain(..=pos);
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            let Ok(event) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            match event.get("type").and_then(Value::as_str).unwrap_or("") {
                "response.output_text.delta" => {
                    if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                        if !delta.is_empty() {
                            text.push_str(delta);
                            on_event(ChatStreamEvent::TextDelta {
                                delta: delta.to_string(),
                            });
                        }
                    }
                }
                "response.reasoning_summary_text.delta" => {
                    if let Some(delta) = event.get("delta").and_then(Value::as_str) {
                        if !delta.is_empty() {
                            thought.push_str(delta);
                            on_event(ChatStreamEvent::ReasoningDelta {
                                delta: delta.to_string(),
                            });
                        }
                    }
                }
                "response.output_item.done" => {
                    if let Some(item) = event.get("item") {
                        if item.get("type").and_then(Value::as_str) == Some("function_call") {
                            let call_id = item
                                .get("call_id")
                                .or_else(|| item.get("id"))
                                .and_then(Value::as_str)
                                .unwrap_or("call_0")
                                .to_string();
                            let name = item
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let arguments = item.get("arguments").cloned().unwrap_or(Value::Null);
                            let input = decode_tool_arguments(&arguments);
                            if !name.is_empty() {
                                let idx = tool_calls.len();
                                on_event(ChatStreamEvent::ToolCallDelta {
                                    index: idx,
                                    name: Some(name.clone()),
                                    arguments: arguments.as_str().map(str::to_string),
                                    input: Some(input.clone()),
                                });
                                tool_calls.push(ToolCall {
                                    id: call_id,
                                    name,
                                    input,
                                    thought_signature: None,
                                });
                            }
                        }
                    }
                }
                "response.completed" => {
                    if let Some(resp) = event.get("response") {
                        if let Some(usage) = resp.get("usage") {
                            input_tokens = usage
                                .get("input_tokens")
                                .and_then(Value::as_u64)
                                .map(|n| n as u32);
                            output_tokens = usage
                                .get("output_tokens")
                                .and_then(Value::as_u64)
                                .map(|n| n as u32);
                            cached_tokens = openai_cached_tokens(usage);
                            thinking_tokens = openai_thinking_tokens(usage);
                        }
                        stop_reason = resp
                            .get("status")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                    }
                }
                "error" | "response.failed" => {
                    let msg = event
                        .get("error")
                        .or_else(|| event.get("response").and_then(|r| r.get("error")))
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or("ChatGPT Codex response failed");
                    return Err(ChatError::Api(msg.to_string()));
                }
                _ => {}
            }
        }
    }

    let final_tools = if tool_calls.is_empty() {
        None
    } else {
        stop_reason = Some("tool_use".to_string());
        Some(tool_calls)
    };
    let final_thought = if thought.trim().is_empty() {
        None
    } else {
        Some(thought)
    };

    if text.trim().is_empty() && final_tools.is_none() {
        return Err(ChatError::MissingResponseText);
    }

    Ok(ProviderReply {
        model,
        text,
        thought: final_thought,
        thinking_blocks: None,
        tool_calls: final_tools,
        stop_reason,
        input_tokens,
        output_tokens,
        cached_tokens,
        thinking_tokens,
    })
}

fn codex_responses_payload(config: &MintConfig, model: &str, request: &ChatRequest) -> Value {
    let instructions = effective_system_instruction(config, request, "openai", model);
    let instructions = if instructions.trim().is_empty() {
        "You are a helpful AI assistant.".to_string()
    } else {
        instructions
    };

    let mut input: Vec<Value> = Vec::new();
    if let Some(messages) = &request.messages {
        for msg in messages {
            match msg.role {
                ChatRole::System => {}
                ChatRole::User => {
                    let mut parts: Vec<Value> = Vec::new();
                    for block in &msg.content {
                        match block {
                            ContentBlock::Text { text } if !text.is_empty() => {
                                parts.push(json!({ "type": "input_text", "text": text }));
                            }
                            ContentBlock::Image { data_uri } if !data_uri.trim().is_empty() => {
                                parts.push(json!({ "type": "input_image", "image_url": data_uri }));
                            }
                            _ => {}
                        }
                    }
                    if !parts.is_empty() {
                        input.push(json!({
                            "role": "user",
                            "content": parts
                        }));
                    }
                }
                ChatRole::Assistant => {
                    let mut text = String::new();
                    for block in &msg.content {
                        match block {
                            ContentBlock::Text { text: t } => text.push_str(t),
                            ContentBlock::ToolUse {
                                id,
                                name,
                                input: args,
                                ..
                            } => {
                                input.push(json!({
                                    "type": "function_call",
                                    "call_id": id,
                                    "name": name,
                                    "arguments": args.to_string(),
                                }));
                            }
                            _ => {}
                        }
                    }
                    if !text.is_empty() {
                        input.push(json!({
                            "role": "assistant",
                            "content": [{ "type": "output_text", "text": text }]
                        }));
                    }
                }
                ChatRole::Tool => {
                    for block in &msg.content {
                        if let ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            ..
                        } = block
                        {
                            input.push(json!({
                                "type": "function_call_output",
                                "call_id": tool_use_id,
                                "output": content,
                            }));
                        }
                    }
                }
            }
        }
    } else {
        let mut parts = vec![json!({ "type": "input_text", "text": request.message })];
        if let Some(image_uri) = request
            .image_data_uri
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            parts.push(json!({ "type": "input_image", "image_url": image_uri }));
        }
        input.push(json!({
            "role": "user",
            "content": parts
        }));
    }

    let mut payload = json!({
        "model": model,
        "instructions": instructions,
        "input": input,
        "store": false,
        "stream": true,
    });

    if let Some(tools) = &request.tools {
        if !tools.is_empty() {
            payload["tools"] = json!(
                tools
                    .iter()
                    .map(|t| json!({
                        "type": "function",
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.parameters,
                    }))
                    .collect::<Vec<_>>()
            );
        }
    }

    payload
}

#[cfg(test)]
mod codex_oauth_tests {
    use super::*;
    use crate::ToolSpec;

    #[test]
    fn codex_responses_payload_preserves_text_images_and_tools() {
        let config = MintConfig {
            ai_provider: "openai".into(),
            openai_auth_method: "oauth".into(),
            ..MintConfig::default()
        };
        let req = ChatRequest {
            message: String::new(),
            system_instruction: "Be helpful.".into(),
            messages: Some(vec![
                ChatMessage {
                    role: ChatRole::User,
                    content: vec![
                        ContentBlock::Text {
                            text: "Inspect this".into(),
                        },
                        ContentBlock::Image {
                            data_uri: "data:image/png;base64,AAAA".into(),
                        },
                    ],
                },
                ChatMessage {
                    role: ChatRole::Assistant,
                    content: vec![ContentBlock::ToolUse {
                        id: "call_1".into(),
                        name: "read_file".into(),
                        input: json!({ "path": "README.md" }),
                        thought_signature: None,
                    }],
                },
                ChatMessage {
                    role: ChatRole::Tool,
                    content: vec![ContentBlock::ToolResult {
                        tool_use_id: "call_1".into(),
                        content: "ok".into(),
                        is_error: false,
                    }],
                },
            ]),
            tools: Some(vec![ToolSpec {
                name: "read_file".into(),
                description: "Reads a file".into(),
                parameters: json!({ "type": "object" }),
            }]),
            ..Default::default()
        };

        let payload = codex_responses_payload(&config, "gpt-5.3-codex", &req);
        assert_eq!(payload["model"], "gpt-5.3-codex");
        assert_eq!(payload["store"], false);
        assert_eq!(payload["stream"], true);
        let input = payload["input"].as_array().expect("input array");
        assert_eq!(input.len(), 3);
        let user_parts = input[0]["content"].as_array().expect("user parts");
        assert_eq!(user_parts[0]["type"], "input_text");
        assert_eq!(user_parts[1]["type"], "input_image");
        assert_eq!(user_parts[1]["image_url"], "data:image/png;base64,AAAA");
        assert_eq!(input[1]["type"], "function_call");
        assert_eq!(input[1]["call_id"], "call_1");
        assert_eq!(input[2]["type"], "function_call_output");
        assert_eq!(input[2]["call_id"], "call_1");
        assert_eq!(payload["tools"][0]["name"], "read_file");
    }
}
