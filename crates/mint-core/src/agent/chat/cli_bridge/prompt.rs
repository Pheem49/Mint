//! Prompt formatting, temporary image materialization, spawn diagnostics, and CLI argv builders.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};

use super::super::{message_text, split_data_uri};
use crate::{ChatError, ChatRequest, ChatRole, ContentBlock, MintConfig};

pub(super) static TEMP_IMAGE_SEQ: AtomicU64 = AtomicU64::new(1);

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
        let path =
            std::env::temp_dir().join(format!("mint-cli-img-{}-{seq}.{ext}", std::process::id()));
        std::fs::write(&path, bytes).ok()?;
        self.paths.push(path.clone());
        Some(path)
    }

    pub(super) fn paths(&self) -> &[PathBuf] {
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

/// Native background commands die with the CLI, which exits after each reply,
/// so lasting ones are handed to Mint. Sent with every prompt: sessions resumed
/// from before this note have never seen it.
fn background_note(request: &ChatRequest) -> Option<String> {
    (!request.plan_mode && request.system_instruction.contains("run_shell (background only)")).then(|| {
        "Note (Mint CLI Bridge): Your own shell commands end when you reply. For a command that must keep running or may take over 2 minutes (dev server, watcher, long build or test run), do not use your native background mode, `&` or `nohup`. Reply ONLY with a Mint JSON action: {\"thought\":\"why\",\"action\":\"run_shell\",\"input\":{\"command\":\"...\",\"description\":\"what it does, in 3-10 words\",\"background\":true}}. Mint runs it, lists it in Background tasks and returns a job_id for the `shell_output` and `kill_shell` actions."
            .to_string()
    })
}

/// The user's open terminals change between replies, so they go with every prompt.
fn terminal_note(request: &ChatRequest) -> Option<String> {
    let offered = request.system_instruction.contains("- read_terminal:");
    let open = crate::user_terminals::overview().filter(|_| offered)?;
    Some(format!(
        "Note (Mint CLI Bridge): Terminals the user has open beside this chat:\n{open}\nWhen they refer to one, or to a command they ran there, look at it by replying ONLY with the Mint JSON action {{\"thought\":\"why\",\"action\":\"read_terminal\",\"input\":{{\"terminal_id\":\"...\"}}}}. Otherwise leave them alone."
    ))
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
                    notes.push(format!(
                        "[Attached Image #{image_idx}: @{}]",
                        path.display()
                    ));
                }
            }
            if !notes.is_empty() {
                parts.push(notes.join("\n"));
            }
        }
    }

    if image_idx > 0 {
        if sys.contains("view_image") {
            parts.push(
                "Note (Mint CLI Bridge): The attached image file(s) listed above (e.g. `@/tmp/mint-cli-img-...`) are temporary files that exist ONLY during this CLI turn and are deleted as soon as you exit. Inspect them NOW using your own native CLI file/image reading tool (e.g. `read_file` / `Read`) BEFORE outputting your Mint JSON response. Do NOT return a Mint `view_image` JSON action for `mint-cli-img-*` paths."
                    .to_string(),
            );
        } else {
            parts.push(
                "Note: The user attached local image file(s) listed above (e.g. `@/path/to/image`). Inspect those image file(s) directly with your file/image reading tool before answering."
                    .to_string(),
            );
        }
    }

    if sys.contains("ask_user") {
        parts.push(
            "Note (Mint CLI Bridge): Native CLI interactive question tools (`question`, `AskUserQuestion`, `ask_question`, `request_user_input`) are disabled in this headless bridge. Whenever you need to ask the user a question or present choices before acting, DO NOT guess and DO NOT mutate files yet — stop immediately and reply ONLY with a Mint `ask_user` JSON action: {\"thought\":\"why you are asking\",\"action\":\"ask_user\",\"input\":{\"query\":\"short question\",\"header\":\"optional tag\",\"multiSelect\":false,\"options\":[{\"label\":\"choice 1\",\"description\":\"optional detail\"}]}} (or pass \"questions\":[...] for multiple sequential questions, up to 5 options each)."
                .to_string(),
        );
    }

    parts.extend(background_note(request));
    parts.extend(terminal_note(request));

    (parts.join("\n\n"), temp_images)
}

pub(super) fn format_resumed_cli_prompt_with_images(
    resume_prompt: &str,
    request: &ChatRequest,
) -> (String, TempCliImages) {
    let mut temp_images = TempCliImages::new();
    let mut parts = vec![resume_prompt.to_string()];
    let mut image_idx = 0usize;
    if let Some(raw_uris) = request.image_data_uri.as_deref() {
        let mut notes = Vec::new();
        for uri in raw_uris.split_whitespace() {
            if let Some(path) = temp_images.materialize_data_uri(uri) {
                image_idx += 1;
                notes.push(format!(
                    "[Attached Image #{image_idx}: @{}]",
                    path.display()
                ));
            }
        }
        if !notes.is_empty() {
            parts.push(notes.join("\n"));
        }
    }
    if image_idx > 0 {
        if request.system_instruction.contains("view_image") {
            parts.push(
                "Note (Mint CLI Bridge): The attached image file(s) listed above (e.g. `@/tmp/mint-cli-img-...`) are temporary files that exist ONLY during this CLI turn and are deleted as soon as you exit. Inspect them NOW using your own native CLI file/image reading tool (e.g. `read_file` / `Read`) BEFORE outputting your Mint JSON response. Do NOT return a Mint `view_image` JSON action for `mint-cli-img-*` paths."
                    .to_string(),
            );
        } else {
            parts.push(
                "Note: The user attached local image file(s) listed above (e.g. `@/path/to/image`). Inspect those image file(s) directly with your file/image reading tool before answering."
                    .to_string(),
            );
        }
    }
    parts.extend(background_note(request));
    parts.extend(terminal_note(request));
    (parts.join("\n\n"), temp_images)
}

pub(super) fn format_cli_spawn_error(
    binary: &str,
    provider: &str,
    error: &std::io::Error,
) -> String {
    let is_arg_too_long = error.raw_os_error() == Some(7)
        || error
            .to_string()
            .to_ascii_lowercase()
            .contains("argument list too long");
    if is_arg_too_long {
        format!(
            "Failed to launch CLI binary '{binary}' for provider '{provider}': {error}. \
             The prompt exceeded the OS command-line argument length limit — try compacting history or starting a new chat."
        )
    } else {
        format!(
            "Failed to launch CLI binary '{binary}' for provider '{provider}': {error}. \
             Install '{binary}' and sign in, or switch Auth Method in Settings."
        )
    }
}

#[cfg(test)]
pub(super) fn build_cli_command(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
) -> Result<(String, String, Vec<String>), ChatError> {
    build_cli_command_with_images(provider, config, request, prompt, &[], None)
}

pub(super) fn build_cli_command_with_images(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
    temp_image_paths: &[PathBuf],
    resume_session_id: Option<&str>,
) -> Result<(String, String, Vec<String>), ChatError> {
    let read_only = request.plan_mode
        || crate::swarm::current_permissions().is_some_and(|p| !p.is_write_capable());
    match provider {
        "openai" => {
            let model = config.openai_model.clone();
            let mut args = vec!["exec".to_string()];
            if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
                args.push("resume".to_string());
                args.push(sid.to_string());
            }
            args.push("--json".to_string());
            args.push("--skip-git-repo-check".to_string());
            if read_only {
                args.push("--sandbox".to_string());
                args.push("read-only".to_string());
            }
            let (thinking_enabled, effort) =
                crate::agent::chat::effective_thinking(config, request, &model);
            if thinking_enabled {
                let codex_effort = match effort.as_str() {
                    "low" => "low",
                    "medium" => "medium",
                    "high" => "high",
                    "extra_high" | "xhigh" | "max" => "xhigh",
                    _ => "medium",
                };
                args.push("-c".to_string());
                args.push(format!("model_reasoning_effort=\"{codex_effort}\""));
                args.push("-c".to_string());
                args.push("model_reasoning_summary=\"detailed\"".to_string());
            }
            if !model.trim().is_empty() {
                args.push("-m".to_string());
                args.push(model.clone());
            }
            // Read prompt from stdin (`-`) for both `codex exec` and `codex exec resume`
            // to avoid OS argv length limits (`E2BIG`).
            args.push("-".to_string());
            Ok(("codex".to_string(), model, args))
        }
        "gemini" => {
            let resolved = crate::provider_auth::resolve_installed_cli_binary("gemini")
                .map(|(bin, _)| bin)
                .unwrap_or("agy");
            if resolved == "agy" {
                // Deliver the prompt to `agy` over stdin instead of `-p <prompt>`
                // so large prompts (>128 KiB Linux MAX_ARG_STRLEN) never fail with
                // `Argument list too long (os error 7)`.
                let mut args = vec!["--output-format".to_string(), "stream-json".to_string()];
                if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
                    args.push("--resume".to_string());
                    args.push(sid.to_string());
                }
                if read_only {
                    args.push("--mode".to_string());
                    args.push("plan".to_string());
                }
                let (thinking_enabled, effort) =
                    crate::agent::chat::effective_thinking(config, request, &config.gemini_model);
                let display_model = if let Some(agy_model) =
                    crate::slash::models::resolve_agy_model_with_effort(
                        &config.gemini_model,
                        thinking_enabled,
                        &effort,
                    ) {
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
            // Deliver prompt via stdin (`-p` without a positional prompt arg)
            // to avoid OS argv length limits (`E2BIG`).
            let mut args = vec![
                "-p".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
            ];
            if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
                args.push("--resume".to_string());
                args.push(sid.to_string());
            }
            if read_only {
                args.push("--permission-mode".to_string());
                args.push("plan".to_string());
            }
            let (thinking_enabled, effort) =
                crate::agent::chat::effective_thinking(config, request, &model);
            if thinking_enabled {
                let claude_effort = match effort.as_str() {
                    "low" => "low",
                    "medium" => "medium",
                    "high" => "high",
                    "extra_high" | "xhigh" | "max" => "max",
                    _ => "medium",
                };
                args.push("--effort".to_string());
                args.push(claude_effort.to_string());
                // Claude Code 2.1.x omits thinking text (`thinking: ""`) in `-p`
                // stream-json unless `showThinkingSummaries` is enabled, and may
                // skip thinking unless `alwaysThinkingEnabled` is set.
                args.push("--settings".to_string());
                args.push(
                    r#"{"alwaysThinkingEnabled":true,"showThinkingSummaries":true}"#.to_string(),
                );
            } else {
                args.push("--settings".to_string());
                args.push(r#"{"alwaysThinkingEnabled":false}"#.to_string());
            }
            if !model.trim().is_empty() {
                args.push("--model".to_string());
                args.push(model.clone());
            }
            Ok(("claude".to_string(), model, args))
        }
        "opencode" => {
            let model = config.opencode_model.trim().to_string();
            let display_model = if model.is_empty() {
                "opencode".to_string()
            } else {
                model.clone()
            };
            let mut args = vec![
                "run".to_string(),
                "--format".to_string(),
                "json".to_string(),
                "--archived".to_string(),
            ];
            if let Some(sid) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
                args.push("--session".to_string());
                args.push(sid.to_string());
            }
            let (thinking_enabled, _effort) =
                crate::agent::chat::effective_thinking(config, request, &display_model);
            if thinking_enabled {
                args.push("--thinking".to_string());
            }
            if read_only {
                args.push("--agent".to_string());
                args.push("plan".to_string());
            } else {
                args.push("--auto".to_string());
            }
            if !model.is_empty() {
                args.push("--model".to_string());
                args.push(model);
            }
            for img_path in temp_image_paths {
                args.push("--file".to_string());
                args.push(img_path.display().to_string());
            }
            // `opencode run` reads the message from stdin when no positional
            // `<message...>` argument is passed, avoiding OS argv limits (`E2BIG`).
            Ok(("opencode".to_string(), display_model, args))
        }
        other => Err(ChatError::UnsupportedProvider(other.to_string())),
    }
}
