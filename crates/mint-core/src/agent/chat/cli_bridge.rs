//! Unified CLI subprocess adapter for provider CLIs (`codex`, `gemini`, `claude`, `opencode`).
//!
//! Lets Mint Agent route chat completions through locally authenticated provider CLIs
//! without requiring separate metered API keys, streaming stdout JSON/NDJSON events
//! back through Mint's standard [`ChatStreamEvent`] + [`ProviderReply`] seam.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use serde_json::Value;

use super::{ProviderReply, message_text, split_data_uri};
use crate::{ChatError, ChatRequest, ChatRole, ChatStreamEvent, ContentBlock, MintConfig};

static TEMP_IMAGE_SEQ: AtomicU64 = AtomicU64::new(1);

/// RAII guard that removes temporary materialized image files once a CLI turn finishes.
pub(crate) struct TempCliImages {
    paths: Vec<PathBuf>,
}

impl TempCliImages {
    fn new() -> Self {
        Self { paths: Vec::new() }
    }

    fn materialize_data_uri(&mut self, data_uri: &str) -> Option<PathBuf> {
        let (mime, b64) = split_data_uri(data_uri, "image/").ok()?;
        let bytes = BASE64_STANDARD.decode(b64.trim()).ok()?;
        let ext = match mime.to_ascii_lowercase().as_str() {
            "image/png" => "png",
            "image/jpeg" | "image/jpg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            "image/bmp" => "bmp",
            _ => "png",
        };
        let seq = TEMP_IMAGE_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "mint-cli-img-{}-{seq}.{ext}",
            std::process::id()
        ));
        std::fs::write(&path, bytes).ok()?;
        self.paths.push(path.clone());
        Some(path)
    }

    #[cfg(test)]
    fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

impl Drop for TempCliImages {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Builds a single self-contained prompt from `ChatRequest` (including system
/// instruction, multi-turn conversation history, and materialized image attachments)
/// for CLI backends.
pub(crate) fn format_cli_prompt(request: &ChatRequest) -> (String, TempCliImages) {
    let mut parts = Vec::new();
    let mut temp_images = TempCliImages::new();
    let mut image_idx = 0usize;

    let sys = request.system_instruction.trim();
    if !sys.is_empty() {
        parts.push(format!("System instructions:\n{sys}"));
    }

    if let Some(messages) = &request.messages {
        if !messages.is_empty() {
            let mut transcript = Vec::new();
            for msg in messages {
                let role_label = match msg.role {
                    ChatRole::System => "System",
                    ChatRole::User => "User",
                    ChatRole::Assistant => "Assistant",
                    ChatRole::Tool => "Tool",
                };
                let mut text = message_text(msg);
                let mut msg_image_notes = Vec::new();
                for block in &msg.content {
                    if let ContentBlock::Image { data_uri } = block {
                        if let Some(path) = temp_images.materialize_data_uri(data_uri) {
                            image_idx += 1;
                            msg_image_notes.push(format!(
                                "[Attached Image #{image_idx}: @{}]",
                                path.display()
                            ));
                        }
                    }
                }
                if !msg_image_notes.is_empty() {
                    if !text.trim().is_empty() {
                        text.push('\n');
                    }
                    text.push_str(&msg_image_notes.join("\n"));
                }
                if !text.trim().is_empty() {
                    transcript.push(format!("[{role_label}]\n{text}"));
                }
            }
            if !transcript.is_empty() {
                parts.push(transcript.join("\n\n"));
            }
        }
    }

    if parts.is_empty() || request.messages.is_none() {
        if !request.message.trim().is_empty() {
            parts.push(request.message.clone());
        }
    }

    // Fallback for single-turn requests that pass `image_data_uri` directly
    // (whitespace-separated data URIs) instead of `ContentBlock::Image`.
    if image_idx == 0 {
        if let Some(raw_uris) = request.image_data_uri.as_deref() {
            let mut notes = Vec::new();
            for uri in raw_uris.split_whitespace() {
                if let Some(path) = temp_images.materialize_data_uri(uri) {
                    image_idx += 1;
                    notes.push(format!("[Attached Image #{image_idx}: @{}]", path.display()));
                }
            }
            if !notes.is_empty() {
                parts.push(notes.join("\n"));
            }
        }
    }

    if image_idx > 0 {
        parts.push(
            "Note: The user attached local image file(s) listed above (e.g. `@/path/to/image`). Inspect those image file(s) directly with your file/image reading tool before answering."
                .to_string(),
        );
    }

    (parts.join("\n\n"), temp_images)
}

/// Parses a single JSON/NDJSON line from a provider CLI into an optional text delta.
pub(crate) fn extract_cli_json_delta(provider: &str, line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        // Plain text fallback for CLIs that output non-JSON lines.
        return Some(format!("{trimmed}\n"));
    };

    match provider {
        "openai" => {
            // Codex CLI `--json` NDJSON format:
            // {"type":"item.completed","item":{"type":"agent_message","text":"..."}}
            // or {"type":"response.output_text.delta","delta":"..."}
            if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                if !delta.is_empty() {
                    return Some(delta.to_string());
                }
            }
            if val.get("type").and_then(Value::as_str) == Some("item.completed") {
                if let Some(item) = val.get("item") {
                    if item.get("type").and_then(Value::as_str) == Some("agent_message") {
                        if let Some(text) = item.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                return Some(text.to_string());
                            }
                        }
                    }
                }
            }
            None
        }
        "gemini" => {
            // Antigravity CLI (`agy -p ... --output-format stream-json`):
            // {"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"..."}}
            if val.get("event").and_then(Value::as_str) == Some("step_update") {
                if let Some(step) = val.get("step_update") {
                    if step.get("step_type").and_then(Value::as_str) == Some("agent_response") {
                        if let Some(delta) = step.get("text_delta").and_then(Value::as_str) {
                            if !delta.is_empty() {
                                return Some(delta.to_string());
                            }
                        }
                    }
                }
                return None;
            }
            // Ignore agy lifecycle/summary events so final text is not duplicated.
            if val.get("event").is_some() {
                return None;
            }

            // Gemini CLI (`gemini -p ... --output-format stream-json`):
            // {"type":"message","role":"assistant","content":"...","delta":true}
            // or {"response":"..."}
            if val.get("type").and_then(Value::as_str) == Some("message")
                && val.get("role").and_then(Value::as_str) == Some("assistant")
            {
                if let Some(content) = val.get("content").and_then(Value::as_str) {
                    if !content.is_empty() {
                        return Some(content.to_string());
                    }
                }
            }
            if let Some(resp) = val.get("response").and_then(Value::as_str) {
                if !resp.is_empty() {
                    return Some(resp.to_string());
                }
            }
            None
        }
        "anthropic" => {
            // Claude Code CLI `--output-format stream-json`:
            // {"type":"assistant","message":{"content":[{"type":"text","text":"..."}]}}
            // or {"type":"result","result":"..."}
            if val.get("type").and_then(Value::as_str) == Some("assistant") {
                if let Some(blocks) = val
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                {
                    let text: String = blocks
                        .iter()
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .collect();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
            None
        }
        "opencode" => {
            // OpenCode CLI `--format json`:
            // {"type":"text","part":{"text":"..."}}
            if val.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(text) = val
                    .get("part")
                    .and_then(|p| p.get("text"))
                    .and_then(Value::as_str)
                {
                    if !text.is_empty() {
                        return Some(text.to_string());
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// Executes a provider CLI subprocess and streams output deltas via `on_event`.
pub(super) async fn stream_cli_reply<F>(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let (prompt, temp_images) = format_cli_prompt(request);
    let (binary, model, args) = build_cli_command(provider, config, request, &prompt)?;
    let workspace = request
        .workspace_path
        .clone()
        .filter(|s| !s.trim().is_empty());
    let provider_owned = provider.to_string();

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();

    let binary_for_task = binary.clone();
    let runner = tokio::task::spawn_blocking(
        move || -> Result<(Option<u32>, Option<u32>, Option<u32>), String> {
        let mut cmd = Command::new(&binary_for_task);
        cmd.args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(ws) = workspace {
            cmd.current_dir(ws);
        }

        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "Failed to launch CLI binary '{binary_for_task}' for provider '{provider_owned}': {e}. Install '{binary_for_task}' and sign in, or switch Auth Method in Settings."
            )
        })?;

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("CLI '{binary_for_task}' did not expose stdout"))?;
        let stderr = child.stderr.take();

        let stderr_handle = std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(err) = stderr {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(&line);
                }
            }
            buf
        });

        let mut emitted_any = false;
        let mut usage_tokens: (Option<u32>, Option<u32>, Option<u32>) = (None, None, None);
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(val) = serde_json::from_str::<Value>(line.trim()) {
                if let Some(u) = val
                    .pointer("/result/usage")
                    .or_else(|| val.pointer("/step_update/usage"))
                    .or_else(|| val.get("usage"))
                {
                    if let Some(i) = u.get("input_tokens").and_then(Value::as_u64) {
                        usage_tokens.0 = Some(i as u32);
                    }
                    if let Some(o) = u.get("output_tokens").and_then(Value::as_u64) {
                        usage_tokens.1 = Some(o as u32);
                    }
                    if let Some(t) = u.get("thinking_tokens").and_then(Value::as_u64) {
                        if t > 0 {
                            usage_tokens.2 = Some(t as u32);
                        }
                    }
                }
            }
            if let Some(delta) = extract_cli_json_delta(&provider_owned, &line) {
                emitted_any = true;
                let _ = tx.send(delta);
            }
        }

        let status = child
            .wait()
            .map_err(|e| format!("Failed waiting for CLI '{binary_for_task}': {e}"))?;
        let stderr_text = stderr_handle.join().unwrap_or_default();

        if !status.success() && !emitted_any {
            let detail = if stderr_text.trim().is_empty() {
                format!("exited with status {status}")
            } else {
                stderr_text.trim().to_string()
            };
            return Err(format!("CLI '{binary_for_task}' failed: {detail}"));
        }
        Ok(usage_tokens)
    });

    let mut accumulated = String::new();
    while let Some(delta) = rx.recv().await {
        accumulated.push_str(&delta);
        on_event(ChatStreamEvent::TextDelta { delta });
    }

    let (input_tokens, output_tokens, thinking_tokens) = match runner.await {
        Ok(Ok(usage)) => usage,
        Ok(Err(msg)) => return Err(ChatError::Api(msg)),
        Err(e) => return Err(ChatError::Api(format!("CLI runner panicked: {e}"))),
    };
    drop(temp_images);

    if accumulated.trim().is_empty() {
        return Err(ChatError::MissingResponseText);
    }

    let thought = thinking_tokens.map(|tokens| {
        let summary = format!("Internal reasoning: {tokens} thinking tokens ({model})");
        on_event(ChatStreamEvent::ReasoningDelta {
            delta: summary.clone(),
        });
        summary
    });

    Ok(ProviderReply {
        model,
        text: accumulated.trim_end().to_string(),
        thought,
        thinking_blocks: None,
        tool_calls: None,
        stop_reason: Some("stop".to_string()),
        input_tokens,
        output_tokens,
    })
}

fn build_cli_command(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
) -> Result<(String, String, Vec<String>), ChatError> {
    match provider {
        "openai" => {
            let model = config.openai_model.clone();
            let mut args = vec![
                "exec".to_string(),
                "--json".to_string(),
                "--skip-git-repo-check".to_string(),
            ];
            if !model.trim().is_empty() {
                args.push("-m".to_string());
                args.push(model.clone());
            }
            args.push(prompt.to_string());
            Ok(("codex".to_string(), model, args))
        }
        "gemini" => {
            let resolved = crate::provider_auth::resolve_installed_cli_binary("gemini")
                .map(|(bin, _)| bin)
                .unwrap_or("agy");
            if resolved == "agy" {
                let mut args = vec![
                    "-p".to_string(),
                    prompt.to_string(),
                    "--output-format".to_string(),
                    "stream-json".to_string(),
                ];
                let (thinking_enabled, effort) =
                    super::effective_thinking(config, request, &config.gemini_model);
                let display_model = if let Some(agy_model) =
                    crate::slash::models::resolve_agy_model_with_effort(
                        &config.gemini_model,
                        thinking_enabled,
                        &effort,
                    )
                {
                    args.push("--model".to_string());
                    args.push(agy_model.clone());
                    agy_model
                } else {
                    "agy".to_string()
                };
                Ok(("agy".to_string(), display_model, args))
            } else {
                let model = config.gemini_model.clone();
                let mut args = vec![
                    "-p".to_string(),
                    prompt.to_string(),
                    "--output-format".to_string(),
                    "stream-json".to_string(),
                ];
                if !model.trim().is_empty() {
                    args.push("-m".to_string());
                    args.push(model.clone());
                }
                Ok(("gemini".to_string(), model, args))
            }
        }
        "anthropic" => {
            let model = config.anthropic_model.clone();
            let mut args = vec![
                "-p".to_string(),
                prompt.to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
            ];
            if !model.trim().is_empty() {
                args.push("--model".to_string());
                args.push(model.clone());
            }
            Ok(("claude".to_string(), model, args))
        }
        "opencode" => {
            let args = vec![
                "run".to_string(),
                "--format".to_string(),
                "json".to_string(),
                prompt.to_string(),
            ];
            Ok(("opencode".to_string(), "opencode".to_string(), args))
        }
        other => Err(ChatError::UnsupportedProvider(other.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_codex_and_gemini_ndjson_events() {
        let codex_line =
            r#"{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"Hello from Codex"}}"#;
        assert_eq!(
            extract_cli_json_delta("openai", codex_line).as_deref(),
            Some("Hello from Codex")
        );

        let gemini_line =
            r#"{"type":"message","role":"assistant","content":"Hello from Gemini","delta":true}"#;
        assert_eq!(
            extract_cli_json_delta("gemini", gemini_line).as_deref(),
            Some("Hello from Gemini")
        );

        let claude_line =
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hello from Claude"}]}}"#;
        assert_eq!(
            extract_cli_json_delta("anthropic", claude_line).as_deref(),
            Some("Hello from Claude")
        );

        let agy_delta = r#"{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"OK"}}"#;
        assert_eq!(
            extract_cli_json_delta("gemini", agy_delta).as_deref(),
            Some("OK")
        );

        let agy_result = r#"{"event":"result","result":{"status":"SUCCESS","response":"OK\n"}}"#;
        assert_eq!(extract_cli_json_delta("gemini", agy_result), None);
    }

    #[test]
    fn formats_cli_prompt_with_system_and_history() {
        let req = ChatRequest {
            message: "ignored when messages present".into(),
            system_instruction: "Be concise.".into(),
            messages: Some(vec![
                crate::ChatMessage::text(ChatRole::User, "Hi"),
                crate::ChatMessage::text(ChatRole::Assistant, "Hello!"),
            ]),
            ..Default::default()
        };
        let (prompt, _temp_images) = format_cli_prompt(&req);
        assert!(prompt.contains("System instructions:\nBe concise."));
        assert!(prompt.contains("[User]\nHi"));
        assert!(prompt.contains("[Assistant]\nHello!"));
    }

    #[test]
    fn formats_cli_prompt_materializes_and_cleans_up_attached_images() {
        let png_uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let req = ChatRequest {
            message: String::new(),
            system_instruction: String::new(),
            messages: Some(vec![crate::ChatMessage {
                role: ChatRole::User,
                content: vec![
                    ContentBlock::Text {
                        text: "What is in [Image #1]?".into(),
                    },
                    ContentBlock::Image {
                        data_uri: png_uri.into(),
                    },
                ],
            }]),
            ..Default::default()
        };

        let temp_path = {
            let (prompt, temp_images) = format_cli_prompt(&req);
            assert_eq!(temp_images.paths().len(), 1);
            let p = temp_images.paths()[0].clone();
            assert!(p.exists(), "temp image should exist while guard is alive");
            assert!(prompt.contains(&format!("[Attached Image #1: @{}]", p.display())));
            assert!(prompt.contains("Inspect those image file(s)"));
            p
        };

        assert!(
            !temp_path.exists(),
            "temp image should be cleaned up when TempCliImages drops"
        );
    }
}
