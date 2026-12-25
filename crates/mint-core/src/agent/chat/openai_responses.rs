//! OpenAI Responses API (`/responses`) adapter.
//!
//! Used by OpenCode Zen for models served exclusively on the OpenAI Responses
//! protocol (e.g. `gpt-5*`, `codex*`, `o3*`, `o4*`) and reusable by any
//! OpenAI-compatible Responses endpoint.

use std::collections::HashMap;

use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{Value, json};

use super::openai::{decode_tool_arguments, send_openai_style_request};
use super::{
    ProviderReply, effective_system_instruction, effective_temperature, effective_thinking,
    extract_think_tag,
};
use crate::{
    ChatError, ChatMessage, ChatRequest, ChatRole, ChatStreamEvent, ContentBlock, MintConfig,
    ToolCall,
};

pub(super) async fn call_openai_responses_at(
    client: &Client,
    config: &MintConfig,
    base_url: &str,
    api_key: &str,
    model: String,
    provider_label: &str,
    request: &ChatRequest,
) -> Result<ProviderReply, ChatError> {
    let base = base_url.trim_end_matches('/');
    let payload = openai_responses_payload(config, &model, request, false)?;
    let response: Value = send_openai_style_request(
        client
            .post(format!("{base}/responses"))
            .bearer_auth(api_key)
            .json(&payload),
        provider_label,
    )
    .await?;
    parse_openai_responses_reply(model, &response)
}

pub(super) async fn stream_openai_responses_at<F>(
    client: &Client,
    config: &MintConfig,
    base_url: &str,
    api_key: &str,
    model: String,
    request: &ChatRequest,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let base = base_url.trim_end_matches('/');
    let payload = openai_responses_payload(config, &model, request, true)?;
    let response = client
        .post(format!("{base}/responses"))
        .bearer_auth(api_key)
        .json(&payload)
        .send()
        .await?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(ChatError::Api(format!("HTTP {status}: {body}")));
    }
    collect_responses_stream(response, model, on_event).await
}

pub(super) fn openai_responses_payload(
    config: &MintConfig,
    model: &str,
    request: &ChatRequest,
    stream: bool,
) -> Result<Value, ChatError> {
    let provider = config.ai_provider.trim().to_ascii_lowercase();
    let effective_sys = effective_system_instruction(config, request, &provider, model);

    let mut instructions = effective_sys;
    let input = if let Some(messages) = &request.messages {
        let (extra_sys, items) = openai_responses_input_items(messages)?;
        if !extra_sys.is_empty() {
            if instructions.trim().is_empty() {
                instructions = extra_sys;
            } else if !instructions.contains(extra_sys.trim()) {
                instructions = format!("{instructions}\n\n{extra_sys}");
            }
        }
        items
    } else {
        let mut parts = vec![json!({ "type": "input_text", "text": request.message })];
        if let Some(uri) = request
            .image_data_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            parts.push(json!({ "type": "input_image", "image_url": uri }));
        }
        vec![json!({
            "type": "message",
            "role": "user",
            "content": parts,
        })]
    };

    let max_output_tokens = request.max_tokens.unwrap_or(8192);
    let mut payload = json!({
        "model": model,
        "stream": stream,
        "input": input,
        "max_output_tokens": max_output_tokens,
    });
    if !instructions.trim().is_empty() {
        payload["instructions"] = json!(instructions);
    }

    let clean_model = model
        .trim()
        .to_ascii_lowercase()
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();
    let is_reasoning_family = clean_model.starts_with("o1")
        || clean_model.starts_with("o3")
        || clean_model.starts_with("o4")
        || clean_model.starts_with("gpt-5")
        || clean_model.contains("codex");

    if !is_reasoning_family {
        payload["temperature"] = json!(effective_temperature(config, request));
    }

    let (thinking_on, effort) = effective_thinking(config, request, model);
    if is_reasoning_family && thinking_on {
        let mapped_effort = match effort.as_str() {
            "extra_high" | "xhigh" => "high",
            other => other,
        };
        payload["reasoning"] = json!({
            "effort": mapped_effort,
            "summary": "auto",
        });
    }

    if let Some(tools) = &request.tools
        && !tools.is_empty()
    {
        let tool_defs: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                })
            })
            .collect();
        payload["tools"] = Value::Array(tool_defs);
        payload["tool_choice"] = json!("auto");
    }

    Ok(payload)
}

fn openai_responses_input_items(
    messages: &[ChatMessage],
) -> Result<(String, Vec<Value>), ChatError> {
    let mut system_parts = Vec::new();
    let mut items = Vec::new();

    for message in messages {
        match message.role {
            ChatRole::System => {
                let text = message
                    .content
                    .iter()
                    .filter_map(|b| match b {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.trim().is_empty() {
                    system_parts.push(text);
                }
            }
            ChatRole::User => {
                let mut content_parts = Vec::new();
                for block in &message.content {
                    match block {
                        ContentBlock::Text { text } if !text.is_empty() => {
                            content_parts.push(json!({ "type": "input_text", "text": text }));
                        }
                        ContentBlock::Image { data_uri } if !data_uri.trim().is_empty() => {
                            content_parts
                                .push(json!({ "type": "input_image", "image_url": data_uri }));
                        }
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content,
                            ..
                        } => {
                            if !content_parts.is_empty() {
                                items.push(json!({
                                    "type": "message",
                                    "role": "user",
                                    "content": std::mem::take(&mut content_parts),
                                }));
                            }
                            items.push(json!({
                                "type": "function_call_output",
                                "call_id": tool_use_id,
                                "output": content,
                            }));
                        }
                        _ => {}
                    }
                }
                if !content_parts.is_empty() {
                    items.push(json!({
                        "type": "message",
                        "role": "user",
                        "content": content_parts,
                    }));
                }
            }
            ChatRole::Assistant => {
                let mut text_parts = Vec::new();
                let mut calls = Vec::new();
                for block in &message.content {
                    match block {
                        ContentBlock::Text { text } if !text.is_empty() => {
                            text_parts.push(json!({ "type": "output_text", "text": text }));
                        }
                        ContentBlock::ToolUse {
                            id,
                            name,
                            input: arguments,
                            ..
                        } => {
                            let args_str = serde_json::to_string(arguments)
                                .unwrap_or_else(|_| "{}".to_string());
                            calls.push(json!({
                                "type": "function_call",
                                "call_id": id,
                                "name": name,
                                "arguments": args_str,
                            }));
                        }
                        _ => {}
                    }
                }
                if !text_parts.is_empty() {
                    items.push(json!({
                        "type": "message",
                        "role": "assistant",
                        "content": text_parts,
                    }));
                }
                items.extend(calls);
            }
            ChatRole::Tool => {
                for block in &message.content {
                    if let ContentBlock::ToolResult {
                        tool_use_id,
                        content,
                        ..
                    } = block
                    {
                        items.push(json!({
                            "type": "function_call_output",
                            "call_id": tool_use_id,
                            "output": content,
                        }));
                    }
                }
            }
        }
    }

    Ok((system_parts.join("\n\n"), items))
}

fn extract_responses_usage(usage: &Value) -> (Option<u32>, Option<u32>, Option<u32>, Option<u32>) {
    let input = usage
        .get("input_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let output = usage
        .get("output_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let cached = usage
        .pointer("/input_tokens_details/cached_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    let thinking = usage
        .pointer("/output_tokens_details/reasoning_tokens")
        .and_then(Value::as_u64)
        .map(|v| v as u32);
    (input, output, cached, thinking)
}

fn extract_responses_stop_reason(resp: &Value) -> Option<String> {
    match resp.get("status").and_then(Value::as_str) {
        Some("incomplete") => {
            let reason = resp
                .pointer("/incomplete_details/reason")
                .and_then(Value::as_str)
                .unwrap_or("length");
            if reason == "max_output_tokens" {
                Some("length".to_string())
            } else {
                Some(reason.to_string())
            }
        }
        Some("completed") => Some("stop".to_string()),
        Some(other) => Some(other.to_string()),
        None => None,
    }
}

pub(super) fn parse_openai_responses_reply(
    model: String,
    response: &Value,
) -> Result<ProviderReply, ChatError> {
    if let Some(err) = response.get("error").filter(|v| !v.is_null()) {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_else(|| err.as_str().unwrap_or("OpenAI Responses API error"));
        return Err(ChatError::Api(msg.to_string()));
    }

    let mut text = String::new();
    let mut thought = String::new();
    let mut tool_calls = Vec::new();

    if let Some(output_items) = response.get("output").and_then(Value::as_array) {
        for item in output_items {
            match item.get("type").and_then(Value::as_str) {
                Some("message") => {
                    if let Some(parts) = item.get("content").and_then(Value::as_array) {
                        for part in parts {
                            if let Some(t) = part.get("text").and_then(Value::as_str) {
                                text.push_str(t);
                            }
                        }
                    }
                }
                Some("reasoning") => {
                    if let Some(summary) = item.get("summary").and_then(Value::as_array) {
                        for part in summary {
                            if let Some(t) = part.get("text").and_then(Value::as_str) {
                                if !thought.is_empty() {
                                    thought.push('\n');
                                }
                                thought.push_str(t);
                            }
                        }
                    }
                }
                Some("function_call") => {
                    let call_id = item
                        .get("call_id")
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("call_0")
                        .to_string();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let raw_args = item.get("arguments").cloned().unwrap_or(Value::Null);
                    let arguments = decode_tool_arguments(&raw_args);
                    if !name.is_empty() {
                        tool_calls.push(ToolCall {
                            id: call_id,
                            name,
                            input: arguments,
                            thought_signature: None,
                        });
                    }
                }
                _ => {}
            }
        }
    }

    if text.is_empty()
        && let Some(top_text) = response.get("output_text").and_then(Value::as_str)
    {
        text.push_str(top_text);
    }

    let (inline_thought, cleaned) = extract_think_tag(&text);
    if thought.trim().is_empty()
        && let Some(th) = inline_thought
    {
        thought = th;
    }

    let (input_tokens, output_tokens, cached_tokens, thinking_tokens) =
        extract_responses_usage(&response["usage"]);

    if cleaned.trim().is_empty() && tool_calls.is_empty() {
        return Err(ChatError::Api(
            "OpenAI Responses API returned an empty response.".into(),
        ));
    }

    Ok(ProviderReply {
        model,
        text: cleaned,
        thought: (!thought.trim().is_empty()).then_some(thought),
        thinking_blocks: None,
        tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
        stop_reason: extract_responses_stop_reason(response),
        input_tokens,
        output_tokens,
        cached_tokens,
        thinking_tokens,
    })
}

#[derive(Default)]
struct ResponsesStreamState {
    text: String,
    thought: String,
    /// Maps Responses `item_id` (or output_index key) -> index in `calls`.
    item_to_call_idx: HashMap<String, usize>,
    calls: Vec<PendingResponsesCall>,
    stop_reason: Option<String>,
    input_tokens: Option<u32>,
    output_tokens: Option<u32>,
    cached_tokens: Option<u32>,
    thinking_tokens: Option<u32>,
}

struct PendingResponsesCall {
    call_id: String,
    name: String,
    arguments: String,
}

impl ResponsesStreamState {
    fn feed_json<F>(&mut self, val: &Value, on_event: &mut F) -> Result<(), ChatError>
    where
        F: FnMut(ChatStreamEvent),
    {
        let ev_type = val.get("type").and_then(Value::as_str).unwrap_or("");
        match ev_type {
            "response.output_text.delta" => {
                if let Some(delta) = val.get("delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.text.push_str(delta);
                    on_event(ChatStreamEvent::TextDelta {
                        delta: delta.to_string(),
                    });
                }
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                if let Some(delta) = val.get("delta").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    self.thought.push_str(delta);
                    on_event(ChatStreamEvent::ReasoningDelta {
                        delta: delta.to_string(),
                    });
                }
            }
            "response.output_item.added" => {
                if let Some(item) = val.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                {
                    let item_id = item
                        .get("id")
                        .and_then(Value::as_str)
                        .or_else(|| val.get("item_id").and_then(Value::as_str))
                        .unwrap_or("")
                        .to_string();
                    let call_id = item
                        .get("call_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if !item_id.is_empty() {
                                item_id.clone()
                            } else {
                                format!("call_{}", self.calls.len())
                            }
                        });
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let arguments = item
                        .get("arguments")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let idx = self.calls.len();
                    self.calls.push(PendingResponsesCall {
                        call_id,
                        name,
                        arguments,
                    });
                    if !item_id.is_empty() {
                        self.item_to_call_idx.insert(item_id, idx);
                    }
                    if let Some(out_idx) = val.get("output_index").and_then(Value::as_u64) {
                        self.item_to_call_idx.insert(format!("idx:{out_idx}"), idx);
                    }
                }
            }
            "response.function_call_arguments.delta" => {
                let delta = val.get("delta").and_then(Value::as_str).unwrap_or("");
                if !delta.is_empty() {
                    let target_idx = val
                        .get("item_id")
                        .and_then(Value::as_str)
                        .and_then(|id| self.item_to_call_idx.get(id).copied())
                        .or_else(|| {
                            val.get("output_index")
                                .and_then(Value::as_u64)
                                .and_then(|i| {
                                    self.item_to_call_idx.get(&format!("idx:{i}")).copied()
                                })
                        });
                    if let Some(idx) = target_idx
                        && let Some(call) = self.calls.get_mut(idx)
                    {
                        call.arguments.push_str(delta);
                    }
                }
            }
            "response.output_item.done" => {
                if let Some(item) = val.get("item")
                    && item.get("type").and_then(Value::as_str) == Some("function_call")
                {
                    let item_id = item.get("id").and_then(Value::as_str).unwrap_or("");
                    let existing_idx = self.item_to_call_idx.get(item_id).copied().or_else(|| {
                        val.get("output_index")
                            .and_then(Value::as_u64)
                            .and_then(|i| self.item_to_call_idx.get(&format!("idx:{i}")).copied())
                    });
                    if let Some(idx) = existing_idx
                        && let Some(call) = self.calls.get_mut(idx)
                    {
                        if call.arguments.is_empty()
                            && let Some(args) = item.get("arguments").and_then(Value::as_str)
                        {
                            call.arguments = args.to_string();
                        }
                        if call.name.is_empty()
                            && let Some(name) = item.get("name").and_then(Value::as_str)
                        {
                            call.name = name.to_string();
                        }
                    } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                        let call_id = item
                            .get("call_id")
                            .or_else(|| item.get("id"))
                            .and_then(Value::as_str)
                            .unwrap_or("call_0")
                            .to_string();
                        let arguments = item
                            .get("arguments")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        self.calls.push(PendingResponsesCall {
                            call_id,
                            name: name.to_string(),
                            arguments,
                        });
                    }
                }
            }
            "response.completed" | "response.incomplete" => {
                let resp = val.get("response").unwrap_or(val);
                self.stop_reason = extract_responses_stop_reason(resp);
                let (inp, out, cached, thinking) = extract_responses_usage(&resp["usage"]);
                if inp.is_some() {
                    self.input_tokens = inp;
                }
                if out.is_some() {
                    self.output_tokens = out;
                }
                if cached.is_some() {
                    self.cached_tokens = cached;
                }
                if thinking.is_some() {
                    self.thinking_tokens = thinking;
                }
            }
            "response.failed" | "error" => {
                let msg = val
                    .pointer("/response/error/message")
                    .or_else(|| val.pointer("/error/message"))
                    .or_else(|| val.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("OpenAI Responses stream error");
                return Err(ChatError::Api(msg.to_string()));
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(self, model: String) -> Result<ProviderReply, ChatError> {
        let (inline_thought, cleaned) = extract_think_tag(&self.text);
        let thought = if !self.thought.trim().is_empty() {
            Some(self.thought)
        } else {
            inline_thought
        };
        let tool_calls: Vec<ToolCall> = self
            .calls
            .into_iter()
            .filter(|c| !c.name.is_empty())
            .map(|c| ToolCall {
                id: c.call_id,
                name: c.name,
                input: decode_tool_arguments(&Value::String(c.arguments)),
                thought_signature: None,
            })
            .collect();

        if cleaned.trim().is_empty() && tool_calls.is_empty() {
            return Err(ChatError::Api(
                "OpenAI Responses stream completed with no content.".into(),
            ));
        }

        Ok(ProviderReply {
            model,
            text: cleaned,
            thought,
            thinking_blocks: None,
            tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
            stop_reason: self.stop_reason,
            input_tokens: self.input_tokens,
            output_tokens: self.output_tokens,
            cached_tokens: self.cached_tokens,
            thinking_tokens: self.thinking_tokens,
        })
    }
}

async fn collect_responses_stream<F>(
    response: reqwest::Response,
    model: String,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let mut state = ResponsesStreamState::default();
    let mut stream = response.bytes_stream();
    // Buffer raw bytes until `\n` so multi-byte UTF-8 sequences (Thai, CJK,
    // emoji) split across TCP chunks are decoded intact rather than corrupted.
    let mut raw_buf: Vec<u8> = Vec::new();

    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        raw_buf.extend_from_slice(&bytes);
        while let Some(pos) = raw_buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = raw_buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes);
            feed_sse_line(&mut state, line.trim(), on_event)?;
        }
    }

    if !raw_buf.is_empty() {
        let line = String::from_utf8_lossy(&raw_buf);
        feed_sse_line(&mut state, line.trim(), on_event)?;
    }

    state.finish(model)
}

fn feed_sse_line<F>(
    state: &mut ResponsesStreamState,
    line: &str,
    on_event: &mut F,
) -> Result<(), ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let Some(data) = line.strip_prefix("data:").map(str::trim) else {
        return Ok(());
    };
    if data.is_empty() || data == "[DONE]" {
        return Ok(());
    }
    if let Ok(val) = serde_json::from_str::<Value>(data) {
        state.feed_json(&val, on_event)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToolSpec;

    #[test]
    fn builds_responses_payload_with_messages_tools_and_reasoning() {
        let mut config = MintConfig::default();
        config.ai_provider = "opencode".into();
        config.thinking_enabled = true;
        config.thinking_effort = "extra_high".into();

        let request = ChatRequest {
            system_instruction: "You are helpful.".into(),
            messages: Some(vec![
                ChatMessage {
                    role: ChatRole::User,
                    content: vec![
                        ContentBlock::Text {
                            text: "Inspect Cargo.toml".into(),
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
                        input: json!({"path": "Cargo.toml"}),
                        thought_signature: None,
                    }],
                },
                ChatMessage {
                    role: ChatRole::Tool,
                    content: vec![ContentBlock::ToolResult {
                        tool_use_id: "call_1".into(),
                        content: "[package]\nname = \"mint\"".into(),
                        is_error: false,
                    }],
                },
            ]),
            tools: Some(vec![ToolSpec {
                name: "read_file".into(),
                description: "Read a file".into(),
                parameters: json!({"type": "object", "properties": {"path": {"type": "string"}}}),
            }]),
            ..Default::default()
        };

        let payload = openai_responses_payload(&config, "gpt-5.4", &request, true).unwrap();
        assert_eq!(payload["model"], "gpt-5.4");
        assert_eq!(payload["stream"], true);
        assert_eq!(payload["instructions"], "You are helpful.");
        assert_eq!(payload["reasoning"]["effort"], "high");
        assert!(payload.get("temperature").is_none());
        let input = payload["input"].as_array().unwrap();
        assert_eq!(input.len(), 3);
        assert_eq!(input[0]["type"], "message");
        assert_eq!(input[0]["content"][1]["type"], "input_image");
        assert_eq!(input[1]["type"], "function_call");
        assert_eq!(input[1]["call_id"], "call_1");
        assert_eq!(input[2]["type"], "function_call_output");
        assert_eq!(input[2]["call_id"], "call_1");
        assert_eq!(payload["tools"][0]["type"], "function");
        assert_eq!(payload["tools"][0]["name"], "read_file");
    }

    #[test]
    fn accumulates_responses_sse_text_reasoning_tool_calls_and_usage() {
        let mut state = ResponsesStreamState::default();
        let mut events = Vec::new();
        let samples = vec![
            json!({"type": "response.reasoning_summary_text.delta", "delta": "Checking file..."}),
            json!({"type": "response.output_text.delta", "delta": "Reading "}),
            json!({"type": "response.output_text.delta", "delta": "Cargo.toml"}),
            json!({
                "type": "response.output_item.added",
                "output_index": 1,
                "item": {"id": "fc_1", "type": "function_call", "call_id": "call_abc", "name": "read_file", "arguments": ""}
            }),
            json!({"type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": "{\"path\":"}),
            json!({"type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": "\"Cargo.toml\"}"}),
            json!({
                "type": "response.completed",
                "response": {
                    "status": "completed",
                    "usage": {
                        "input_tokens": 1200,
                        "output_tokens": 85,
                        "input_tokens_details": {"cached_tokens": 400},
                        "output_tokens_details": {"reasoning_tokens": 30}
                    }
                }
            }),
        ];

        for sample in &samples {
            state
                .feed_json(sample, &mut |ev| events.push(ev))
                .expect("feed event");
        }
        let reply = state.finish("gpt-5.4".into()).expect("finish");
        assert_eq!(reply.text, "Reading Cargo.toml");
        assert_eq!(reply.thought.as_deref(), Some("Checking file..."));
        assert_eq!(reply.stop_reason.as_deref(), Some("stop"));
        assert_eq!(reply.input_tokens, Some(1200));
        assert_eq!(reply.output_tokens, Some(85));
        assert_eq!(reply.cached_tokens, Some(400));
        assert_eq!(reply.thinking_tokens, Some(30));
        let calls = reply.tool_calls.unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "call_abc");
        assert_eq!(calls[0].name, "read_file");
        assert_eq!(calls[0].input["path"], "Cargo.toml");
    }

    #[test]
    fn maps_incomplete_max_output_tokens_to_length_stop_reason() {
        let mut state = ResponsesStreamState::default();
        state
            .feed_json(
                &json!({"type": "response.output_text.delta", "delta": "Partial..."}),
                &mut |_| {},
            )
            .unwrap();
        state
            .feed_json(
                &json!({
                    "type": "response.incomplete",
                    "response": {
                        "status": "incomplete",
                        "incomplete_details": {"reason": "max_output_tokens"}
                    }
                }),
                &mut |_| {},
            )
            .unwrap();
        let reply = state.finish("gpt-5.4".into()).unwrap();
        assert_eq!(reply.stop_reason.as_deref(), Some("length"));
    }
}
