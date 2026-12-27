//! Unified CLI subprocess adapter for provider CLIs (`codex`, `gemini`, `claude`, `opencode`).
//!
//! Lets Mint Agent route chat completions through locally authenticated provider CLIs
//! without requiring separate metered API keys, streaming stdout JSON/NDJSON events
//! back through Mint's standard [`ChatStreamEvent`] + [`ProviderReply`] seam.

mod agy_image;
mod codex_app_server;
mod jobs;
mod parser;
mod permission;
mod persistent_agy;
mod process_guard;
mod prompt;
mod session;
mod tools;

#[cfg(test)]
mod tests;

pub(crate) use agy_image::generate_agy_image;

use std::io::{BufRead, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use super::ProviderReply;
use super::cli_subagents::ExternalSubagentWatcher;
use crate::memory::CliBridgeSessionKey as CliSessionKey;
use crate::{ChatError, ChatRequest, ChatStreamEvent, MintConfig};

use codex_app_server::{CodexTurn, CodexTurnSettings};
use jobs::CliJobs;
use parser::{CliStreamChunk, CliUsageTokens, extract_cli_stream_events, format_cli_failure_error};
use permission::{
    PermissionSender, answer_claude_control_request, claude_user_message, current_permission_sender,
};
use persistent_agy::{
    PersistentAgyTurnGuard, build_persistent_agy_args, evict_persistent_agy_session,
    get_or_spawn_persistent_agy_session, is_agy_turn_terminal_event,
};
use process_guard::{CliProcessGuard, CliProcessSlot};
use prompt::{
    build_cli_command_with_images, format_cli_prompt, format_cli_spawn_error,
    format_resumed_cli_prompt_with_images,
};
use session::{
    clear_cli_session_key, cli_session_cache_key, extract_cli_session_id, lookup_cli_session_id,
    mark_cli_session_synced, remember_cli_session_id, with_missed_turns,
};
use tools::{CliInterceptedQuestion, CliToolTracker};

pub(crate) use permission::forward_cli_permissions;
pub(crate) use session::clear_cli_session_for_chat;
pub(crate) use tools::{is_raster_image_path, normalize_cli_tool};

/// Buffers streaming text deltas for a CLI turn so mid-turn progress
/// narrations before tool calls (or between multi-step reasoning turns) are
/// flushed live as [`ChatStreamEvent::ExternalStatusNote`] in the activity
/// timeline rather than concatenated onto the final reply at the end of the run.
#[derive(Debug, Default)]
struct CliTextBuffer {
    pending: String,
    last_flushed: String,
    step_sealed: bool,
}

impl CliTextBuffer {
    fn push_delta(&mut self, delta: &str) -> Option<String> {
        if delta.is_empty() {
            return None;
        }
        let flushed = if self.step_sealed && !delta.trim().is_empty() {
            self.flush_as_note()
        } else {
            None
        };
        self.step_sealed = false;
        self.pending.push_str(delta);
        flushed
    }

    fn flush_before_tool(&mut self) -> Option<String> {
        self.step_sealed = false;
        self.flush_as_note()
    }

    fn mark_step_boundary(&mut self) {
        if !self.pending.trim().is_empty() {
            self.step_sealed = true;
        }
    }

    fn flush_as_note(&mut self) -> Option<String> {
        let trimmed = self.pending.trim();
        if trimmed.is_empty() {
            self.pending.clear();
            return None;
        }
        let note = trimmed.to_string();
        self.last_flushed = note.clone();
        self.pending.clear();
        Some(note)
    }

    fn finish(self) -> String {
        let trimmed = self.pending.trim_end();
        if !trimmed.is_empty() {
            trimmed.to_string()
        } else {
            self.last_flushed
        }
    }
}

/// Shared turn-level stream state used by both one-shot subprocess runs
/// (`run_cli_subprocess_once`) and persistent `agy` turns (`run_persistent_agy_turn`).
struct CliTurnStreamState {
    model: String,
    text_buffer: CliTextBuffer,
    emitted_step_thought: bool,
    emitted_any_event: bool,
    intercepted_question: Option<CliInterceptedQuestion>,
    subagent_watcher: ExternalSubagentWatcher,
    jobs: CliJobs,
}

impl CliTurnStreamState {
    fn new(model: String, jobs: CliJobs) -> Self {
        Self {
            jobs,
            model,
            text_buffer: CliTextBuffer::default(),
            emitted_step_thought: false,
            emitted_any_event: false,
            intercepted_question: None,
            subagent_watcher: ExternalSubagentWatcher::new(),
        }
    }

    fn dispatch_chunk<F>(&mut self, chunk: CliStreamChunk, on_event: &mut F)
    where
        F: FnMut(ChatStreamEvent),
    {
        match chunk {
            CliStreamChunk::TextDelta(delta) => {
                if let Some(note) = self.text_buffer.push_delta(&delta) {
                    self.emitted_any_event = true;
                    on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                }
            }
            CliStreamChunk::ToolStart {
                call_id,
                action,
                input,
            } => {
                self.emitted_any_event = true;
                self.jobs.started(&call_id, &action, &input);
                if let Some(note) = self.text_buffer.flush_before_tool() {
                    on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                }
                on_event(ChatStreamEvent::ExternalToolStart {
                    call_id,
                    action,
                    input,
                    subagent: None,
                });
            }
            CliStreamChunk::ToolEnd {
                call_id,
                action,
                input,
                result,
                success,
                elapsed_ms,
            } => {
                self.emitted_any_event = true;
                self.jobs
                    .ended(&call_id, &action, &input, &result, success, elapsed_ms);
                if let Some(note) = self.text_buffer.flush_before_tool() {
                    on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                }
                if action == "manage_subagents" {
                    for ev in self.subagent_watcher.on_manage_subagents(&input) {
                        on_event(ev);
                    }
                }
                on_event(ChatStreamEvent::ExternalToolEnd {
                    call_id,
                    action,
                    input,
                    result,
                    success,
                    elapsed_ms,
                    subagent: None,
                });
            }
            CliStreamChunk::ToolImages { call_id, data_uris } => {
                self.emitted_any_event = true;
                on_event(ChatStreamEvent::ExternalToolImages { call_id, data_uris });
            }
            CliStreamChunk::ThoughtStep {
                id,
                thought,
                elapsed_ms,
            } => {
                self.emitted_any_event = true;
                self.text_buffer.mark_step_boundary();
                self.emitted_step_thought = true;
                let formatted = if thought.starts_with("Internal reasoning:") {
                    format!("{thought} ({})", self.model)
                } else {
                    thought
                };
                on_event(ChatStreamEvent::ExternalThought {
                    id,
                    thought: formatted,
                    elapsed_ms,
                });
            }
            CliStreamChunk::ParentConversation(conv_id) => {
                self.subagent_watcher.set_parent_conversation(conv_id);
            }
            CliStreamChunk::SubagentSpawn(spawn_event) => {
                let sub_events = self.subagent_watcher.register_spawn(spawn_event);
                if !sub_events.is_empty() {
                    self.emitted_any_event = true;
                    if let Some(note) = self.text_buffer.flush_before_tool() {
                        on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                    }
                    for ev in sub_events {
                        on_event(ev);
                    }
                }
            }
            CliStreamChunk::ParentSystemMessage => {
                let sub_events = self.subagent_watcher.on_parent_system_message();
                if !sub_events.is_empty() {
                    self.emitted_any_event = true;
                    if let Some(note) = self.text_buffer.flush_before_tool() {
                        on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                    }
                    for ev in sub_events {
                        on_event(ev);
                    }
                }
            }
            CliStreamChunk::AskUserIntercepted(question) => {
                if let Some(note) = self.text_buffer.flush_before_tool() {
                    self.emitted_any_event = true;
                    on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                }
                if self.intercepted_question.is_none() {
                    self.intercepted_question = Some(question);
                }
            }
            CliStreamChunk::ContextCompaction { status, message } => {
                self.emitted_any_event = true;
                if let Some(note) = self.text_buffer.flush_before_tool() {
                    on_event(ChatStreamEvent::ExternalStatusNote { text: note });
                }
                on_event(ChatStreamEvent::ContextCompaction { status, message });
            }
            CliStreamChunk::FatalError(_) => {}
        }
    }

    fn poll_subagents<F>(&mut self, on_event: &mut F)
    where
        F: FnMut(ChatStreamEvent),
    {
        let sub_events = self.subagent_watcher.poll_transcripts();
        if !sub_events.is_empty() {
            self.emitted_any_event = true;
            if sub_events
                .iter()
                .any(|ev| matches!(ev, ChatStreamEvent::ExternalSubagentFinished { .. }))
                && let Some(note) = self.text_buffer.flush_before_tool()
            {
                on_event(ChatStreamEvent::ExternalStatusNote { text: note });
            }
            for ev in sub_events {
                on_event(ev);
            }
        }
    }

    fn finish_subagents<F>(&mut self, exited_ok: bool, on_event: &mut F)
    where
        F: FnMut(ChatStreamEvent),
    {
        for ev in self.subagent_watcher.finish_all_remaining(exited_ok) {
            self.emitted_any_event = true;
            on_event(ev);
        }
    }

    fn finalize<F>(
        mut self,
        usage: CliUsageTokens,
        on_event: &mut F,
    ) -> Result<ProviderReply, ChatError>
    where
        F: FnMut(ChatStreamEvent),
    {
        let final_text = if let Some(question) = self.intercepted_question {
            question.to_mint_ask_user_decision_json()
        } else {
            let text = self.text_buffer.finish();
            if text.trim().is_empty() {
                return Err(ChatError::MissingResponseText);
            }
            self.emitted_any_event = true;
            on_event(ChatStreamEvent::TextDelta {
                delta: text.clone(),
            });
            text
        };

        let thought = if self.emitted_step_thought {
            None
        } else {
            usage.thinking_tokens.map(|tokens| {
                let summary = format!(
                    "Internal reasoning: {tokens} thinking tokens ({})",
                    self.model
                );
                self.emitted_any_event = true;
                on_event(ChatStreamEvent::ReasoningDelta {
                    delta: summary.clone(),
                });
                summary
            })
        };

        Ok(ProviderReply {
            model: self.model,
            text: final_text,
            thought,
            thinking_blocks: None,
            tool_calls: None,
            stop_reason: Some("stop".to_string()),
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cached_tokens: usage.cached_tokens,
            thinking_tokens: usage.thinking_tokens,
        })
    }
}

/// Executes a provider CLI subprocess and streams output deltas via `on_event`.
///
/// For `agy`, keeps a warm persistent `--input-format stream-json --output-format stream-json`
/// subprocess per [`CliSessionKey`] so follow-up turns skip cold startup, auth,
/// eligibility checks, and telemetry shutdown timeouts, falling back transparently
/// to a one-shot subprocess if persistent mode fails before emitting output.
///
/// When `request.cli_resume_prompt` is set and a cached CLI session exists for
/// `(provider, chat_id)` (e.g. immediately after `ask_user`), attempts to resume
/// that session (`agy --resume`, `opencode --session`, `claude --resume`,
/// `codex exec resume`) with the concise follow-up prompt to preserve KV cache
/// and file-read context. If the resumed invocation fails, transparently clears
/// the cached session and retries once with the full prompt.
pub(super) async fn stream_cli_reply<F>(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let session_key = cli_session_cache_key(provider, config, request);
    let result = run_cli_turn(provider, config, request, session_key.as_ref(), on_event).await;
    if result.is_ok()
        && let Some(key) = session_key.as_ref()
    {
        mark_cli_session_synced(key);
    }
    result
}

async fn run_cli_turn<F>(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    session_key: Option<&CliSessionKey>,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let resume_prompt = request
        .cli_resume_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|prompt| match session_key {
            Some(key) => with_missed_turns(key, prompt),
            None => prompt.to_string(),
        });

    if provider == "gemini"
        && let Some(key) = session_key
        && key.binary == "agy"
    {
        let cached_session_id = lookup_cli_session_id(key);
        let (prompt, temp_images, resume_sid_for_spawn) = if let (Some(sid), Some(rp)) =
            (cached_session_id.as_deref(), resume_prompt.as_deref())
        {
            let (p, imgs) = format_resumed_cli_prompt_with_images(rp, request);
            (p, imgs, Some(sid))
        } else {
            let (p, imgs) = format_cli_prompt(request);
            (p, imgs, cached_session_id.as_deref())
        };
        let mut emitted_any_event = false;
        let persistent_res = run_persistent_agy_turn(
            key,
            config,
            request,
            &prompt,
            resume_sid_for_spawn,
            &mut emitted_any_event,
            on_event,
        )
        .await;
        drop(temp_images);
        match persistent_res {
            Ok(reply) => return Ok(reply),
            Err(err) if emitted_any_event => return Err(err),
            Err(_) => {
                // Persistent stream-json failed before producing visible output
                // (e.g. older `agy` binary or broken pipe). Evict it and fall back
                // cleanly to the standard one-shot subprocess path.
                evict_persistent_agy_session(key);
            }
        }
    }

    let resume_candidate = resume_prompt.and_then(|resume_prompt| {
        let key = session_key?;
        lookup_cli_session_id(key).map(|sid| (key.clone(), sid, resume_prompt))
    });

    if let Some((key, session_id, resume_prompt)) = resume_candidate {
        let (resumed_prompt, temp_images) =
            format_resumed_cli_prompt_with_images(&resume_prompt, request);
        let resumed = run_cli_subprocess_once(
            provider,
            config,
            request,
            &resumed_prompt,
            temp_images.paths(),
            Some(&session_id),
            Some(&key),
            on_event,
        )
        .await;
        drop(temp_images);
        match resumed {
            Ok(reply) => return Ok(reply),
            Err(_) => {
                // Resumed session may have been invalidated by an earlier kill/abort/restart;
                // clear it and fall back cleanly to a fresh CLI run with full context.
                clear_cli_session_key(&key);
            }
        }
    }

    let (prompt, temp_images) = format_cli_prompt(request);
    let result = run_cli_subprocess_once(
        provider,
        config,
        request,
        &prompt,
        temp_images.paths(),
        None,
        session_key,
        on_event,
    )
    .await;
    drop(temp_images);
    result
}

async fn run_persistent_agy_turn<F>(
    key: &CliSessionKey,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
    resume_session_id: Option<&str>,
    emitted_any_event: &mut bool,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let (model, args) = build_persistent_agy_args(config, request, resume_session_id);
    let resolved_binary = crate::provider_auth::resolve_installed_cli_binary("gemini")
        .filter(|(bin, _)| *bin == "agy")
        .map(|(_, path)| path.to_string_lossy().to_string())
        .unwrap_or_else(|| "agy".to_string());
    let workspace = request
        .workspace_path
        .clone()
        .filter(|s| !s.trim().is_empty());

    let (session_arc, _reused) = get_or_spawn_persistent_agy_session(
        key,
        &resolved_binary,
        &model,
        &args,
        workspace.as_deref(),
        resume_session_id,
    )
    .map_err(ChatError::Api)?;

    // Declared BEFORE `session` mutex guard so on drop/cancellation `session`
    // unlocks first and `turn_guard` can kill & reap the process immediately.
    let mut turn_guard = PersistentAgyTurnGuard {
        key,
        completed: false,
    };
    let mut session = session_arc.lock().await;

    if let Err(err) = session.send_user_message(prompt) {
        return Err(ChatError::Api(err));
    }

    let mut emitted_structured_text_since_error = false;
    let mut fatal_error: Option<String> = None;
    let mut last_plain_stdout: Option<String> = None;
    let mut usage_tokens = CliUsageTokens::default();
    let mut tool_tracker = CliToolTracker::with_workspace(workspace.as_deref().map(PathBuf::from));
    let mut saw_terminal_event = false;
    let agy_process = CliProcessSlot::default();
    agy_process.set(session.process_id());
    let mut stream_state =
        CliTurnStreamState::new(model, CliJobs::new(request, "gemini", agy_process));

    let mut subagent_poll = tokio::time::interval(std::time::Duration::from_millis(250));
    subagent_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            biased;
            maybe_line = session.stdout_rx.recv() => {
                let Some(line) = maybe_line else {
                    session.alive = false;
                    break;
                };
                let trimmed = line.trim();
                let parsed_json = serde_json::from_str::<Value>(trimmed).ok();
                if let Some(ref val) = parsed_json {
                    usage_tokens.update_from_json(val);
                    if let Some(sid) = extract_cli_session_id("gemini", val) {
                        session.session_id = Some(sid.clone());
                        remember_cli_session_id(key, &sid);
                    }
                } else if !trimmed.is_empty() {
                    last_plain_stdout = Some(trimmed.to_string());
                }

                for chunk in extract_cli_stream_events("gemini", &line, &mut tool_tracker) {
                    match &chunk {
                        CliStreamChunk::AskUserIntercepted(_) => {
                            stream_state.dispatch_chunk(chunk, on_event);
                            session.kill_and_reap();
                            saw_terminal_event = true;
                            break;
                        }
                        CliStreamChunk::FatalError(err) => {
                            fatal_error = Some(err.clone());
                            emitted_structured_text_since_error = false;
                        }
                        CliStreamChunk::TextDelta(_) if parsed_json.is_some() => {
                            emitted_structured_text_since_error = true;
                            stream_state.dispatch_chunk(chunk, on_event);
                        }
                        _ => stream_state.dispatch_chunk(chunk, on_event),
                    }
                }

                if stream_state.intercepted_question.is_some() {
                    break;
                }
                if let Some(ref val) = parsed_json
                    && is_agy_turn_terminal_event(val)
                {
                    saw_terminal_event = true;
                    break;
                }
            }
            _ = subagent_poll.tick(), if stream_state.subagent_watcher.has_active() => {
                stream_state.poll_subagents(on_event);
            }
        }
    }

    let exited_ok = saw_terminal_event && fatal_error.is_none();
    let intercepted = stream_state.intercepted_question.is_some();
    for chunk in tool_tracker.flush_unfinished(exited_ok || intercepted) {
        stream_state.dispatch_chunk(chunk, on_event);
    }
    stream_state.finish_subagents(exited_ok, on_event);
    *emitted_any_event = stream_state.emitted_any_event;

    if !saw_terminal_event {
        let stderr_text = session.drain_stderr_snapshot();
        return Err(ChatError::Api(format_cli_failure_error(
            &resolved_binary,
            None,
            fatal_error.as_deref(),
            &stderr_text,
            last_plain_stdout.as_deref(),
        )));
    }

    if !intercepted
        && let Some(err) = fatal_error.as_deref()
        && !emitted_structured_text_since_error
    {
        let stderr_text = session.drain_stderr_snapshot();
        return Err(ChatError::Api(format_cli_failure_error(
            &resolved_binary,
            None,
            Some(err),
            &stderr_text,
            last_plain_stdout.as_deref(),
        )));
    }

    let reply = stream_state.finalize(usage_tokens, on_event);
    if session.alive && !session.has_exited() {
        turn_guard.completed = true;
    }
    reply
}

/// Prefix of the error returned when `codex app-server` cannot start a turn.
const CODEX_APP_SERVER_UNAVAILABLE: &str = "Codex app-server unavailable: ";

/// How long `codex app-server` may take to open a thread. Only the handshake is
/// timed: a turn can run for hours or wait on the user.
const CODEX_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long `claude` may take to exit after its turn's `result` event.
const CLAUDE_EXIT_GRACE: Duration = Duration::from_secs(2);

#[allow(clippy::too_many_arguments)]
async fn run_cli_subprocess_once<F>(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
    temp_image_paths: &[PathBuf],
    resume_session_id: Option<&str>,
    session_key: Option<&CliSessionKey>,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let mut permissions = current_permission_sender();
    let mut force_read_only = false;
    loop {
        let result = run_cli_subprocess_attempt(
            provider,
            config,
            request,
            prompt,
            temp_image_paths,
            resume_session_id,
            session_key,
            permissions.clone(),
            force_read_only,
            on_event,
        )
        .await;
        match result {
            // Nothing ran yet: fall back to `codex exec`, which cannot prompt.
            Err(ChatError::Api(message))
                if permissions.is_some() && message.starts_with(CODEX_APP_SERVER_UNAVAILABLE) =>
            {
                crate::log_background_warning(message);
                permissions = None;
                force_read_only = true;
            }
            result => return result,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_cli_subprocess_attempt<F>(
    provider: &str,
    config: &MintConfig,
    request: &ChatRequest,
    prompt: &str,
    temp_image_paths: &[PathBuf],
    resume_session_id: Option<&str>,
    session_key: Option<&CliSessionKey>,
    permissions: Option<PermissionSender>,
    force_read_only: bool,
    on_event: &mut F,
) -> Result<ProviderReply, ChatError>
where
    F: FnMut(ChatStreamEvent),
{
    let (binary, model, mut args) = build_cli_command_with_images(
        provider,
        config,
        request,
        prompt,
        temp_image_paths,
        resume_session_id,
    )?;
    let stdin_prompt = matches!(binary.as_str(), "agy" | "claude" | "codex" | "opencode")
        .then(|| prompt.to_string());
    let resolved_binary = crate::provider_auth::resolve_installed_cli_binary(provider)
        .filter(|(bin, _)| *bin == binary)
        .map(|(_, path)| path.to_string_lossy().to_string())
        .unwrap_or_else(|| binary.clone());
    let workspace = request
        .workspace_path
        .clone()
        .filter(|s| !s.trim().is_empty());
    let provider_owned = provider.to_string();
    if force_read_only && binary == "codex" {
        // `-c` works for both `exec` and `exec resume`; `-` stays last.
        let at = args.len().saturating_sub(1);
        args.splice(
            at..at,
            ["-c", "sandbox_mode=\"read-only\""].map(String::from),
        );
    }
    // With an approver in scope, `claude` and `codex` ask instead of denying.
    let codex_permissions = permissions.clone().filter(|_| binary == "codex");
    let permissions = permissions.filter(|_| binary == "claude");
    let read_only = request.plan_mode
        || crate::swarm::current_permissions().is_some_and(|p| !p.is_write_capable());
    if permissions.is_some() {
        // Override an `auto`/`bypassPermissions` default from Claude settings.
        if !args.iter().any(|arg| arg == "--permission-mode") {
            args.extend(["--permission-mode", "default"].map(String::from));
        }
        // A sandbox still lets commands write, so never for a read-only turn.
        if !read_only
            && let Some(sandbox) = crate::approval_policy::current()
                .and_then(|policy| policy.claude_sandbox_settings())
        {
            permission::add_claude_settings(&mut args, sandbox);
        }
        args.extend(
            [
                "--input-format",
                "stream-json",
                "--permission-prompt-tool",
                "stdio",
            ]
            .map(String::from),
        );
    }
    let stdin_prompt = stdin_prompt.map(|prompt| match permissions {
        Some(_) => claude_user_message(&prompt),
        None => prompt,
    });
    let turn_images = temp_image_paths.to_vec();
    let codex_settings = codex_permissions.is_some().then(|| {
        args = vec!["app-server".to_string()];
        let (thinking, effort) = crate::agent::chat::effective_thinking(config, request, &model);
        CodexTurnSettings {
            model: model.clone(),
            effort: thinking.then(|| match effort.as_str() {
                "low" | "medium" | "high" => effort.clone(),
                "extra_high" | "xhigh" | "max" => "xhigh".to_string(),
                _ => "medium".to_string(),
            }),
            workspace: workspace.clone(),
            resume_thread_id: resume_session_id.map(str::to_string),
            prompt: prompt.to_string(),
            read_only,
        }
    });
    let stdin_prompt = stdin_prompt.filter(|_| codex_settings.is_none());
    let needs_stdin = stdin_prompt.is_some() || codex_settings.is_some();
    let session_key_owned = session_key.cloned();

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<CliStreamChunk>();

    let is_claude = binary == "claude";
    let binary_for_task = resolved_binary;
    // Dropping this turn (Esc, Stop, Ctrl+C) kills the CLI and its commands.
    let process_guard = CliProcessGuard::default();
    let process_slot = process_guard.0.clone();
    let runner = tokio::task::spawn_blocking(move || -> Result<CliUsageTokens, String> {
        let mut cmd = Command::new(&binary_for_task);
        cmd.args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if needs_stdin {
            cmd.stdin(Stdio::piped());
        }
        if let Some(ws) = &workspace {
            cmd.current_dir(ws);
        }
        if is_claude {
            // The turn ends at `result`, so nothing may be left for later: slow
            // commands time out and subagents finish inside the turn instead.
            cmd.env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1");
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format_cli_spawn_error(&binary_for_task, &provider_owned, &e))?;
        process_slot.set(child.id());

        // The control protocol needs stdin open for replies until the turn's
        // `result` event; otherwise it closes once the prompt is written.
        let control_stdin = Arc::new(Mutex::new(None));
        // `app-server` gets the prompt inside `turn/start` instead.
        let mut codex = match (codex_permissions, codex_settings) {
            (Some(sender), Some(settings)) => child
                .stdin
                .take()
                .map(|stdin| CodexTurn::start(stdin, sender, settings)),
            _ => None,
        };
        // Dropping the sender disarms the watchdog.
        let mut handshake_watchdog = codex.is_some().then(|| {
            let (armed, disarmed) = std::sync::mpsc::channel::<()>();
            let slot = process_slot.clone();
            std::thread::spawn(move || {
                if disarmed.recv_timeout(CODEX_HANDSHAKE_TIMEOUT)
                    == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                {
                    slot.kill();
                }
            });
            armed
        });
        if let Some(prompt_text) = stdin_prompt
            && let Some(mut stdin) = child.stdin.take()
        {
            let keep_open = permissions.is_some().then(|| control_stdin.clone());
            std::thread::spawn(move || {
                // Lock before writing so a reply cannot overtake the prompt.
                let mut slot = keep_open
                    .as_ref()
                    .map(|slot| slot.lock().unwrap_or_else(|e| e.into_inner()));
                let _ = stdin.write_all(prompt_text.as_bytes());
                let _ = stdin.flush();
                if let Some(slot) = slot.as_mut() {
                    **slot = Some(stdin);
                }
            });
        }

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

        let mut emitted_structured_text_since_error = false;
        let mut fatal_error: Option<String> = None;
        let mut last_plain_stdout: Option<String> = None;
        let mut usage_tokens = CliUsageTokens::default();
        let mut tool_tracker =
            CliToolTracker::with_workspace(workspace.as_deref().map(PathBuf::from));
        let mut intercepted_question = false;
        // Each `app-server` message stands for zero or more `exec` events.
        let mut codex_done = false;
        let mut claude_done = false;
        // Outlives the loop so a CLI that is still exiting can write to it.
        let mut stdout_lines = BufReader::new(stdout).lines().map_while(Result::ok);
        'stdout_lines: for raw_line in stdout_lines.by_ref() {
            let lines = match codex.as_mut() {
                Some(turn) => turn.handle(&raw_line),
                None => vec![raw_line],
            };
            for line in lines {
                let trimmed = line.trim();
                let parsed_json = serde_json::from_str::<Value>(trimmed).ok();
                if let Some(ref val) = parsed_json {
                    usage_tokens.update_from_json(val);
                    if let Some(ref sender) = permissions {
                        if let Some(reply) =
                            answer_claude_control_request(val, sender, read_only, &turn_images)
                        {
                            let mut slot = control_stdin.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(stdin) = slot.as_mut() {
                                let _ = stdin.write_all(reply.as_bytes());
                                let _ = stdin.flush();
                            }
                            continue;
                        }
                    }
                    if is_claude && val.get("type").and_then(Value::as_str) == Some("result") {
                        claude_done = true;
                        control_stdin
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .take();
                    }
                    if provider_owned == "anthropic" {
                        crate::system::provider_usage::record_claude_rate_limit_event(val);
                    }
                    if let Some(ref key) = session_key_owned
                        && let Some(sid) = extract_cli_session_id(&provider_owned, val)
                    {
                        remember_cli_session_id(key, &sid);
                    }
                } else if !trimmed.is_empty() {
                    last_plain_stdout = Some(trimmed.to_string());
                }
                for chunk in extract_cli_stream_events(&provider_owned, &line, &mut tool_tracker) {
                    match &chunk {
                        CliStreamChunk::AskUserIntercepted(_) => {
                            let _ = tx.send(chunk);
                            intercepted_question = true;
                            let _ = child.kill();
                            break 'stdout_lines;
                        }
                        CliStreamChunk::FatalError(err) => {
                            fatal_error = Some(err.clone());
                            emitted_structured_text_since_error = false;
                        }
                        CliStreamChunk::TextDelta(_) if parsed_json.is_some() => {
                            emitted_structured_text_since_error = true;
                        }
                        _ => {}
                    }
                    let _ = tx.send(chunk);
                }
            }
            // Reading on would wait for leftover background work, whose
            // completion starts another turn that replaces this answer.
            if claude_done {
                break;
            }
            if let Some(turn) = codex.as_ref() {
                if turn.started() {
                    handshake_watchdog.take();
                }
                if let Some(error) = turn.handshake_error.as_deref() {
                    process_slot.kill();
                    let _ = child.wait();
                    // A failed resume is retried as a fresh turn by the caller.
                    return Err(if turn.resuming() {
                        format!("Codex could not resume the thread: {error}")
                    } else {
                        format!("{CODEX_APP_SERVER_UNAVAILABLE}{error}")
                    });
                }
                // The server outlives the turn, so stop it ourselves.
                if turn.done {
                    codex_done = true;
                    let _ = child.kill();
                    break;
                }
            }
        }
        if let Some(turn) = codex.as_ref()
            && !turn.started()
            && !turn.resuming()
        {
            process_slot.clear();
            let _ = child.wait();
            return Err(format!(
                "{CODEX_APP_SERVER_UNAVAILABLE}it did not start the turn"
            ));
        }
        let mut stopped_after_result = false;
        if claude_done {
            let deadline = std::time::Instant::now() + CLAUDE_EXIT_GRACE;
            while matches!(child.try_wait(), Ok(None)) {
                if std::time::Instant::now() >= deadline {
                    process_slot.kill();
                    stopped_after_result = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        process_slot.clear();
        let status = child
            .wait()
            .map_err(|e| format!("Failed waiting for CLI '{binary_for_task}': {e}"))?;
        let exited_cleanly =
            codex_done || status.success() || (stopped_after_result && fatal_error.is_none());
        for chunk in tool_tracker.flush_unfinished(exited_cleanly || intercepted_question) {
            let _ = tx.send(chunk);
        }
        let stderr_text = stderr_handle.join().unwrap_or_default();

        if !intercepted_question && !exited_cleanly {
            return Err(format_cli_failure_error(
                &binary_for_task,
                status.code(),
                fatal_error.as_deref(),
                &stderr_text,
                last_plain_stdout.as_deref(),
            ));
        }
        if !intercepted_question
            && let Some(err) = fatal_error.as_deref()
            && !emitted_structured_text_since_error
        {
            return Err(format_cli_failure_error(
                &binary_for_task,
                status.code(),
                Some(err),
                &stderr_text,
                last_plain_stdout.as_deref(),
            ));
        }
        Ok(usage_tokens)
    });

    let mut stream_state = CliTurnStreamState::new(
        model,
        CliJobs::new(request, provider, process_guard.0.clone()),
    );
    let mut subagent_poll = tokio::time::interval(std::time::Duration::from_millis(250));
    subagent_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            biased;
            maybe_chunk = rx.recv() => {
                let Some(chunk) = maybe_chunk else {
                    break;
                };
                stream_state.dispatch_chunk(chunk, on_event);
            }
            _ = subagent_poll.tick(), if stream_state.subagent_watcher.has_active() => {
                stream_state.poll_subagents(on_event);
            }
        }
    }

    let runner_res = runner.await;
    let exited_ok = matches!(&runner_res, Ok(Ok(_)));
    stream_state.finish_subagents(exited_ok, on_event);

    let usage = match runner_res {
        Ok(Ok(usage)) => usage,
        Ok(Err(msg)) => return Err(ChatError::Api(msg)),
        Err(e) => return Err(ChatError::Api(format!("CLI runner panicked: {e}"))),
    };

    stream_state.finalize(usage, on_event)
}
