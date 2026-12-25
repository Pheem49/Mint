use super::*;

const NETWORK_RETRY_ATTEMPTS: usize = 4;
const NETWORK_RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(5);

pub(super) enum AgentStreamChunk {
    DirectText(String),
    FinalSummary(String),
    ExternalToolCompleted {
        action: String,
        input: Value,
        success: bool,
    },
}

pub(super) async fn stream_chat_with_network_retry(
    config: &MintConfig,
    request: &ChatRequest,
    thought_id: &str,
    thought_started: Instant,
    fast_mode: bool,
    progress: &mut (dyn FnMut(AgentProgress) + Send),
    stream_json_prompt: bool,
    allow_final_stream: bool,
    on_stream_chunk: &mut (dyn FnMut(AgentStreamChunk) + Send),
) -> Result<(ChatResponse, Option<String>), ChatError> {
    let mut attempt = 0;
    let tools_enabled = request
        .tools
        .as_ref()
        .is_some_and(|tools| !tools.is_empty());
    loop {
        let mut summary_stream = FinishSummaryStream::default();
        let result = stream_chat_events_with_fallback(config, request, |event| match event {
            ChatStreamEvent::ReasoningDelta { delta } if !fast_mode && !delta.is_empty() => {
                progress(AgentProgress::ThinkingDelta {
                    id: thought_id.to_owned(),
                    delta,
                    elapsed_ms: thought_started.elapsed().as_millis() as u64,
                    subagent: None,
                });
            }
            ChatStreamEvent::TextDelta { delta } if allow_final_stream => {
                if stream_json_prompt {
                    summary_stream.push_json_prompt(&delta, &mut |chunk| {
                        on_stream_chunk(AgentStreamChunk::FinalSummary(chunk));
                    });
                } else {
                    summary_stream.push_native_text(&delta, tools_enabled, &mut |chunk| {
                        on_stream_chunk(AgentStreamChunk::DirectText(chunk));
                    });
                }
            }
            ChatStreamEvent::ToolCallDelta {
                index,
                name,
                arguments,
                input,
            } if allow_final_stream => summary_stream.push_tool_call(
                index,
                name.as_deref(),
                arguments.as_deref(),
                input.as_ref(),
                &mut |chunk| on_stream_chunk(AgentStreamChunk::FinalSummary(chunk)),
            ),
            ChatStreamEvent::ExternalToolStart {
                call_id,
                action,
                input,
                subagent,
            } => {
                progress(AgentProgress::ToolStart {
                    call_id: Some(call_id),
                    action,
                    input,
                    subagent,
                });
            }
            ChatStreamEvent::ExternalToolEnd {
                call_id,
                action,
                input,
                result,
                success,
                elapsed_ms,
                subagent,
            } => {
                if success && action == "view_image" && subagent.is_none() {
                    if let Some(outcome) = persist_external_viewed_image(&call_id, &input, request)
                    {
                        if !outcome.artifacts.is_empty() {
                            progress(AgentProgress::ToolArtifacts {
                                call_id: call_id.clone(),
                                artifacts: outcome.artifacts,
                                warnings: outcome.warnings,
                            });
                        }
                    }
                }
                let status = if success {
                    crate::integrations::mcp_result::ToolStatus::Success
                } else {
                    crate::integrations::mcp_result::ToolStatus::Failed
                };
                let is_root = subagent.is_none();
                progress(AgentProgress::ToolEnd {
                    call_id: Some(call_id),
                    elapsed_ms,
                    status: Some(status),
                    action: action.clone(),
                    input: input.clone(),
                    result,
                    subagent,
                });
                if is_root {
                    on_stream_chunk(AgentStreamChunk::ExternalToolCompleted {
                        action,
                        input,
                        success,
                    });
                }
            }
            ChatStreamEvent::ExternalSubagentStarted {
                subagent,
                profile,
                task,
            } => {
                progress(AgentProgress::SubagentStarted {
                    subagent,
                    profile,
                    task,
                    subagent_id: None,
                    background: false,
                });
            }
            ChatStreamEvent::ExternalSubagentFinished {
                subagent,
                status,
                elapsed_ms,
                steps,
                summary_preview,
            } => {
                progress(AgentProgress::SubagentFinished {
                    subagent,
                    status,
                    elapsed_ms,
                    steps,
                    summary_preview,
                    subagent_id: None,
                });
            }
            ChatStreamEvent::ExternalThought {
                id,
                thought,
                elapsed_ms,
            } if !fast_mode && !thought.is_empty() => {
                progress(AgentProgress::ExtendedThinking {
                    id: Some(id),
                    thought,
                    elapsed_ms,
                    subagent: None,
                });
            }
            ChatStreamEvent::ExternalStatusNote { text } if !text.trim().is_empty() => {
                progress(AgentProgress::Thought {
                    thought: text,
                    subagent: None,
                });
            }
            ChatStreamEvent::ContextCompaction { status, message } => {
                progress(AgentProgress::ContextCompaction {
                    subagent: None,
                    status,
                    message,
                });
            }
            _ => {}
        })
        .await;
        match result {
            Err(ChatError::NetworkUnavailable) if attempt < NETWORK_RETRY_ATTEMPTS => {
                attempt += 1;
                progress(AgentProgress::WaitingForNetwork {
                    attempt,
                    max_attempts: NETWORK_RETRY_ATTEMPTS,
                });
                tokio::time::sleep(NETWORK_RETRY_DELAY).await;
            }
            Ok((response, fallback)) => {
                if !stream_json_prompt
                    && allow_final_stream
                    && !provider_truncated_response(response.stop_reason.as_deref())
                    && response
                        .tool_calls
                        .as_ref()
                        .is_none_or(|calls| calls.is_empty())
                    && !response.text.is_empty()
                {
                    // Flush any remaining unstreamed direct text (such as a short
                    // single-line reply held while checking if a tool call followed).
                    summary_stream.finish_native_text(&response.text, &mut |chunk| {
                        on_stream_chunk(AgentStreamChunk::DirectText(chunk));
                    });
                }
                return Ok((response, fallback));
            }
            other => return other,
        }
    }
}

#[derive(Default)]
pub(super) struct FinishSummaryStream {
    pub(super) tool_names: std::collections::HashMap<usize, String>,
    pub(super) tool_arguments: std::collections::HashMap<usize, String>,
    pub(super) json_prompt: String,
    pub(super) emitted: String,
    pub(super) native_text: String,
    pub(super) native_emitted: String,
}

impl FinishSummaryStream {
    pub(super) fn push_tool_call(
        &mut self,
        index: usize,
        name_delta: Option<&str>,
        arguments_delta: Option<&str>,
        input: Option<&serde_json::Value>,
        on_chunk: &mut (dyn FnMut(String) + Send),
    ) {
        if let Some(name) = name_delta {
            self.tool_names.insert(index, name.to_owned());
        }
        if let Some(arguments) = arguments_delta {
            self.tool_arguments
                .entry(index)
                .or_default()
                .push_str(arguments);
        }
        if let Some(input) = input {
            self.tool_arguments.insert(index, input.to_string());
        }
        if self
            .tool_names
            .get(&index)
            .is_some_and(|name| name == "finish")
        {
            if let Some(summary) = input
                .and_then(|val| val.get("summary"))
                .and_then(Value::as_str)
            {
                self.emit_new_text(summary, on_chunk);
            } else if let Some(arguments) = self.tool_arguments.get(&index)
                && let Some(summary) = json_string_field_prefix(arguments, "summary")
            {
                self.emit_new_text(&summary, on_chunk);
            }
        }
    }

    pub(super) fn push_json_prompt(
        &mut self,
        delta: &str,
        on_chunk: &mut (dyn FnMut(String) + Send),
    ) {
        self.json_prompt.push_str(delta);
        if json_string_field_prefix(&self.json_prompt, "action").as_deref() == Some("finish")
            && let Some(summary) = json_string_field_prefix(&self.json_prompt, "summary")
        {
            self.emit_new_text(&summary, on_chunk);
        }
    }

    pub(super) fn push_native_text(
        &mut self,
        delta: &str,
        tools_enabled: bool,
        on_chunk: &mut (dyn FnMut(String) + Send),
    ) {
        if delta.is_empty() {
            return;
        }
        self.native_text.push_str(delta);
        if !self.tool_names.is_empty() {
            return;
        }
        let trimmed = self.native_text.trim_start();
        if trimmed.is_empty() {
            return;
        }
        let ready_to_stream = !tools_enabled
            || !self.native_emitted.is_empty()
            || trimmed
                .find('\n')
                .is_some_and(|nl| !trimmed[nl + 1..].trim().is_empty())
            || trimmed.chars().count() > 160;
        if ready_to_stream {
            let current = trimmed.to_owned();
            self.emit_new_native_text(&current, on_chunk);
        }
    }

    pub(super) fn finish_native_text(
        &mut self,
        full_text: &str,
        on_chunk: &mut (dyn FnMut(String) + Send),
    ) {
        let trimmed = full_text.trim_start();
        if !self.tool_names.is_empty() || trimmed.is_empty() {
            return;
        }
        self.emit_new_native_text(trimmed, on_chunk);
    }

    pub(super) fn emit_new_text(&mut self, text: &str, on_chunk: &mut (dyn FnMut(String) + Send)) {
        if !text.starts_with(&self.emitted) || text.len() == self.emitted.len() {
            return;
        }
        let delta = text[self.emitted.len()..].to_owned();
        self.emitted.push_str(&delta);
        on_chunk(delta);
    }

    pub(super) fn emit_new_native_text(
        &mut self,
        text: &str,
        on_chunk: &mut (dyn FnMut(String) + Send),
    ) {
        if !text.starts_with(&self.native_emitted) || text.len() == self.native_emitted.len() {
            return;
        }
        let delta = text[self.native_emitted.len()..].to_owned();
        self.native_emitted.push_str(&delta);
        on_chunk(delta);
    }
}

pub(super) fn unstreamed_summary_remainder<'a>(
    summary: &'a str,
    streamed_finish: &str,
    streamed_direct: &str,
) -> &'a str {
    let streamed_finish = streamed_finish.trim();
    if !streamed_finish.is_empty()
        && let Some(remainder) = summary.strip_prefix(streamed_finish)
    {
        return remainder;
    }

    let streamed_direct = streamed_direct.trim();
    if !streamed_direct.is_empty()
        && let Some(remainder) = summary.strip_prefix(streamed_direct)
    {
        return remainder;
    }

    summary
}

/// Reads a JSON string-valued property even while its value is still arriving.
/// It skips quoted values and only recognizes actual object keys, so a mention
/// of `"summary"` inside a thought or another string cannot leak to the chat.
pub(super) fn json_string_field_prefix(input: &str, field: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor] != b'"' {
            cursor += 1;
            continue;
        }
        let start = cursor;
        cursor += 1;
        let mut escaped = false;
        let mut end = None;
        while cursor < bytes.len() {
            match (bytes[cursor], escaped) {
                (b'"', false) => {
                    end = Some(cursor);
                    cursor += 1;
                    break;
                }
                (b'\\', false) => escaped = true,
                (_, true) => escaped = false,
                _ => {}
            }
            cursor += 1;
        }
        if end.is_none() {
            break;
        }
        let Ok(key) = serde_json::from_str::<String>(&input[start..cursor]) else {
            continue;
        };
        if key != field {
            continue;
        }
        let mut value_start = cursor;
        while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
            value_start += 1;
        }
        if value_start >= bytes.len() || bytes[value_start] != b':' {
            continue;
        }
        value_start += 1;
        while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
            value_start += 1;
        }
        if value_start >= bytes.len() || bytes[value_start] != b'"' {
            continue;
        }
        let value_content_start = value_start + 1;
        let mut value_cursor = value_content_start;
        let mut value_escaped = false;
        while value_cursor < bytes.len() {
            match (bytes[value_cursor], value_escaped) {
                (b'"', false) => {
                    return serde_json::from_str::<String>(&input[value_start..value_cursor + 1])
                        .ok();
                }
                (b'\\', false) => value_escaped = true,
                (_, true) => value_escaped = false,
                _ => {}
            }
            value_cursor += 1;
        }
        // Close a temporary copy of an incomplete string. Invalid partial
        // escapes (e.g. half a `\\uXXXX`) are held until the next provider delta.
        let partial = format!("\"{}\"", &input[value_content_start..]);
        return serde_json::from_str::<String>(&partial).ok();
    }
    None
}

/// Persists a raster image inspected by an external CLI tool (`view_image`) into
/// Mint's artifact store so Desktop and Web UIs can render inline thumbnails and
/// keep previews working even after temporary CLI image files are cleaned up.
fn persist_external_viewed_image(
    call_id: &str,
    input: &Value,
    request: &ChatRequest,
) -> Option<crate::integrations::mcp_result::ToolOutcome> {
    let raw_path = input.get("path").and_then(Value::as_str)?.trim();
    if raw_path.is_empty() {
        return None;
    }

    let path_buf = {
        let candidate = Path::new(raw_path);
        if candidate.is_absolute() {
            candidate.to_path_buf()
        } else if let Some(workspace) = request
            .workspace_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            Path::new(workspace).join(candidate)
        } else {
            candidate.to_path_buf()
        }
    };

    let meta = std::fs::metadata(&path_buf).ok()?;
    if !meta.is_file()
        || meta.len() == 0
        || meta.len() > crate::media::tool_images::ORIGINAL_LIMIT as u64
    {
        return None;
    }

    let mime = match path_buf
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("bmp") => "image/bmp",
        _ => return None,
    };

    let bytes = std::fs::read(&path_buf).ok()?;
    let name = path_buf
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image.png");
    let chat = request.chat_id.as_deref().unwrap_or("cli");

    crate::media::tool_images::save(&bytes, mime, name, chat, call_id, "view_image", None).ok()
}
