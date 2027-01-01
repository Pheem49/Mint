use crate::background::{BackgroundJobs, JobStatus};
use crate::{BLUE, BOLD, DIM, ERROR, MINT, RESET, WARN};
use crate::{agent, image};
use anyhow::Result;
use mint_core::approval_policy::ApprovalMode;
use mint_core::{CHAT_CLI_ID, MemoryStore, MintConfig};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

mod chat_tui;
pub mod command_ui;
mod commands;
mod composer;
mod confirm;
mod format;
mod input_box;
mod picker;
mod resume_picker;
mod slash_commands;
mod thought_viewer;
mod tool_activity;

pub(crate) use chat_tui::TuiHandle;
pub(crate) use chat_tui::restore_terminal;
#[cfg(test)]
pub(crate) use chat_tui::{ChatTui, ChatViewState};
pub use command_ui::*;
pub use commands::*;
pub use confirm::*;
pub use format::*;
pub use input_box::*;
pub use picker::*;
pub use resume_picker::*;
pub use slash_commands::*;
pub use thought_viewer::*;

pub fn truncate_utf8(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let take_count = max_chars.saturating_sub(3).max(1);
    let prefix: String = text.chars().take(take_count).collect();
    format!("{prefix}...")
}

pub static SESSION_APPROVED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Separate from `SESSION_APPROVED`: gates only the agent's high-risk
/// "Security Authorization" prompts, so approving "Entire Session" for a
/// routine shell/skill confirmation can never silently wave through an
/// unrelated, higher-stakes agent action.
pub static SECURITY_SESSION_APPROVED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

static CLI_MIC_RECORDING: Mutex<Option<mint_core::mic_transcribe::MicRecordingHandle>> =
    Mutex::new(None);

pub(crate) fn is_cli_voice_recording() -> bool {
    CLI_MIC_RECORDING
        .lock()
        .map(|guard| guard.is_some())
        .unwrap_or(false)
}

pub(crate) fn start_cli_voice_recording() -> std::result::Result<(), String> {
    let mut guard = CLI_MIC_RECORDING
        .lock()
        .map_err(|_| "Voice recorder lock poisoned".to_string())?;
    if guard.is_some() {
        return Err("A voice recording is already in progress.".to_string());
    }
    let handle = mint_core::mic_transcribe::start_recording().map_err(|e| e.to_string())?;
    *guard = Some(handle);
    Ok(())
}

pub(crate) fn stop_cli_voice_recording() -> std::result::Result<Option<Vec<u8>>, String> {
    let handle = CLI_MIC_RECORDING
        .lock()
        .map_err(|_| "Voice recorder lock poisoned".to_string())?
        .take();
    match handle {
        Some(h) => mint_core::mic_transcribe::stop_recording(h)
            .map(Some)
            .map_err(|e| e.to_string()),
        None => Ok(None),
    }
}

pub struct InteractiveSession {
    pub chat_id: String,
    pub config: MintConfig,
    pub current_dir: PathBuf,
    pub fast_mode: bool,
    pub plan_mode: bool,
    pub pending_image: Option<String>,       // base64 data URI
    pub history: Vec<String>,                // previously submitted input lines, oldest first
    pub jobs: BackgroundJobs, // /bg jobs running (or finished) outside the prompt loop
    pub active_coop_room: Option<String>, // active Co-op channel/DM room id when in /co-op mode
    pub active_coop_session: Option<String>, // active Co-op room session id (isolates context per task)
}

/// What Shift+Tab steps through: how much runs without asking, and Plan.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnMode {
    pub plan: bool,
    pub approvals: ApprovalMode,
}

impl TurnMode {
    fn of(session: &InteractiveSession) -> Self {
        Self {
            plan: session.plan_mode,
            approvals: ApprovalMode::from_config(&session.config),
        }
    }

    /// Ask first → Accept edits → Plan → Auto → Ask first.
    fn next(self, with_plan: bool) -> Self {
        let (plan, approvals) = match (self.plan, self.approvals) {
            (true, _) => (false, ApprovalMode::Auto),
            (false, ApprovalMode::Ask) => (false, ApprovalMode::AcceptEdits),
            (false, ApprovalMode::AcceptEdits) if with_plan => (true, ApprovalMode::AcceptEdits),
            (false, ApprovalMode::AcceptEdits) => (false, ApprovalMode::Auto),
            (false, ApprovalMode::Auto) => (false, ApprovalMode::Ask),
        };
        Self { plan, approvals }
    }

    /// Moves to the next mode and saves it. Plan lasts only for this session.
    pub fn cycle(&mut self, with_plan: bool) -> Result<(), String> {
        let next = self.next(with_plan);
        if next.approvals != self.approvals && !cfg!(test) {
            mint_core::approval_policy::save_mode(next.approvals)?;
        }
        *self = next;
        Ok(())
    }

    pub fn label(self) -> &'static str {
        match (self.plan, self.approvals) {
            (true, _) => "[Plan]",
            (false, ApprovalMode::Ask) => "[Agent]",
            (false, ApprovalMode::AcceptEdits) => "[Agent · Accept edits]",
            (false, ApprovalMode::Auto) => "[Agent · Auto]",
        }
    }

    pub fn notice(self) -> String {
        if self.plan {
            "Plan: investigates read-only and shows a plan first".into()
        } else {
            format!(
                "{}: {}",
                self.approvals.label(),
                self.approvals.description()
            )
        }
    }
}

pub struct InteractiveInput {
    pub text: String,
    pub pasted_image: Option<String>,
    pub switch_mode: bool,
}

/// What the slash-command router wants the loop to do next.
pub enum SlashResult {
    /// Command handled — continue loop without sending to agent.
    Handled,
    /// Pass this (possibly modified) query to the agent.
    ForwardToAgent(String),
    /// Break out of the loop.
    Exit,
}

type FullScreenUi = (
    chat_tui::ChatTui,
    Arc<Mutex<chat_tui::ChatViewState>>,
    TuiHandle,
);

async fn run_interactive_agent_turn(
    task: String,
    session: &mut InteractiveSession,
    pinned_mcp_server: Option<String>,
    tui: &mut Option<FullScreenUi>,
    pending_inputs: &mut std::collections::VecDeque<String>,
) -> crate::TurnOutcome {
    let mut options = agent::AgentOptions {
        fast_mode: session.fast_mode,
        plan_mode: session.plan_mode,
        queueing: true,
        pinned_mcp_server,
        image_name: None,
        chat_id: Some(session.chat_id.clone()),
        tui: None,
    };
    let image = session.pending_image.take();
    if let Some((terminal, state, handle)) = tui.as_mut() {
        if let Err(error) = terminal.resume() {
            return crate::TurnOutcome {
                error: Some(error),
                ..Default::default()
            };
        }
        if !pending_inputs.is_empty() {
            handle.seed_queued(pending_inputs.drain(..));
        }
        options.tui = Some(handle.clone());
        let current_dir = session.current_dir.clone();
        let config = session.config.clone();
        let task = tokio::spawn(async move {
            crate::run_code_agent_with_saved_image(
                &task,
                &current_dir,
                &config,
                image,
                None,
                options,
            )
            .await
        });
        let result = terminal.drive_agent(handle, task).await;
        if let Ok(mut state) = state.lock() {
            session.plan_mode = state.mode.plan;
            state.advance_sync_cursor();
        }
        match result {
            Ok(outcome) => outcome,
            Err(error) => crate::TurnOutcome {
                queued: handle.take_queued(),
                draft: handle.draft(),
                force_send: handle.take_force_send(),
                error: Some(error),
            },
        }
    } else {
        crate::run_code_agent_with_saved_image(
            &task,
            &session.current_dir,
            &session.config,
            image,
            None,
            options,
        )
        .await
    }
}

fn report_interactive_turn_error(tui: &Option<FullScreenUi>, error: &anyhow::Error) {
    if let Some((_, _, handle)) = tui {
        let formatted = mint_core::format_turn_failure_message(&error.to_string());
        let notice = if formatted.starts_with("⚠ ") {
            formatted
        } else {
            format!("Turn failed: {formatted}")
        };
        handle.push_notice(notice);
    } else {
        print_turn_error(error);
    }
}

/// Applies the result of a completed, interrupted, or force-sent turn:
/// - **Force Send** (`Ctrl+S` / `Ctrl+Enter` / `Alt+Enter`): interrupts the
///   active turn and dispatches the queued message(s) immediately.
/// - **Normal interrupt / error** (`Esc`, `Ctrl+C`, API failure): preserves
///   queued message(s) by restoring them into the composer instead of dropping
///   them.
/// - **Normal completion**: enqueues any follow-up prompts for the next turn.
fn apply_turn_outcome(
    outcome: crate::TurnOutcome,
    pending_inputs: &mut std::collections::VecDeque<String>,
    pending_draft: &mut Option<String>,
    tui: &Option<FullScreenUi>,
) {
    if outcome.force_send {
        if outcome.error.is_some() {
            if let Some((_, _, handle)) = tui {
                handle.push_notice("Interrupted current turn · Sending queued message…");
            } else {
                println!("{DIM}Interrupted current turn · Sending queued message…{RESET}");
            }
        }
        pending_inputs.extend(outcome.queued);
        *pending_draft = outcome.draft;
        return;
    }

    if let Some(error) = outcome.error {
        report_interactive_turn_error(tui, &error);
        if !outcome.queued.is_empty() {
            let count = outcome.queued.len();
            let label = if count == 1 {
                "1 queued message".to_string()
            } else {
                format!("{count} queued messages")
            };
            if let Some((_, _, handle)) = tui {
                handle.restore_queued_to_composer(&outcome.queued);
                handle.set_notice(format!("Restored {label} to input"));
            } else {
                let mut combined = outcome.queued.join("\n");
                if let Some(existing) = outcome.draft.filter(|d| !d.is_empty()) {
                    combined.push('\n');
                    combined.push_str(&existing);
                }
                *pending_draft = Some(combined);
                println!("{DIM}Restored {label} to input{RESET}");
            }
        } else {
            *pending_draft = outcome.draft;
        }
        return;
    }

    pending_inputs.extend(outcome.queued);
    *pending_draft = outcome.draft;
}

async fn run_interactive_coop_turn(
    prompt: String,
    room_id: String,
    session: &mut InteractiveSession,
    tui: &mut Option<FullScreenUi>,
    pending_inputs: &mut std::collections::VecDeque<String>,
) -> crate::TurnOutcome {
    let store = match mint_core::coop::CoopStore::open_default() {
        Ok(store) => store,
        Err(e) => {
            return crate::TurnOutcome {
                error: Some(anyhow::anyhow!("Failed to open Co-op store: {e}")),
                ..Default::default()
            };
        }
    };
    let request = mint_core::coop::CoopTurnRequest {
        room_id: room_id.clone(),
        session_id: session.active_coop_session.clone(),
        prompt: prompt.clone(),
        workspace_path: Some(session.current_dir.to_string_lossy().to_string()),
        user_name: None,
        fast_mode: session.fast_mode,
    };

    if let Some((terminal, _state, handle)) = tui.as_mut() {
        handle.clear_coop_swarm();
        if !pending_inputs.is_empty() {
            handle.seed_queued(pending_inputs.drain(..));
        }
        let emit_handle = handle.clone();
        let agent_names_by_id: Arc<Mutex<std::collections::HashMap<String, String>>> =
            Arc::new(Mutex::new(std::collections::HashMap::new()));
        let emit_names = agent_names_by_id.clone();
        let resolved_session_id: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let emit_session_id = resolved_session_id.clone();

        let emit = Arc::new(move |event: mint_core::coop::CoopEvent| match event {
            mint_core::coop::CoopEvent::RunStarted {
                session_id,
                session_title,
                ..
            } => {
                if let Ok(mut guard) = emit_session_id.lock() {
                    *guard = Some(session_id);
                }
                emit_handle.set_coop_session_title(session_title);
            }
            mint_core::coop::CoopEvent::DelegationPlanned { tasks, .. } => {
                let summary: Vec<String> = tasks
                    .iter()
                    .map(|t| format!("@{}: {}", t.agent_handle, t.instruction))
                    .collect();
                if !summary.is_empty() {
                    emit_handle.push_notice(format!("Co-op plan:\n  • {}", summary.join("\n  • ")));
                }
            }
            mint_core::coop::CoopEvent::AgentStarted { message, .. } => {
                let name = message.agent_name.as_deref().unwrap_or("Agent");
                let role = message.agent_role.as_deref().unwrap_or("Agent");
                let color = message.agent_color.as_deref().unwrap_or("#10b981");
                let model = message.model.as_deref().unwrap_or("");
                if let Some(ref aid) = message.agent_id
                    && let Ok(mut map) = emit_names.lock()
                {
                    map.insert(aid.clone(), name.to_string());
                }
                emit_handle.coop_agent_start(message.id, name, role, color, model);
            }
            mint_core::coop::CoopEvent::AgentChunk {
                message_id, delta, ..
            } => {
                emit_handle.coop_agent_chunk(message_id, &delta);
            }
            mint_core::coop::CoopEvent::AgentProgress {
                agent_id, progress, ..
            } => {
                let name = emit_names
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&agent_id).cloned())
                    .unwrap_or(agent_id);
                emit_handle.coop_agent_progress(&name, &progress);
            }
            mint_core::coop::CoopEvent::AgentFinished {
                message,
                elapsed_ms,
                error,
                ..
            } => {
                let name = message.agent_name.as_deref().unwrap_or("Agent");
                let role = message.agent_role.as_deref().unwrap_or("Agent");
                let color = message.agent_color.as_deref().unwrap_or("#10b981");
                let model = message.model.as_deref().unwrap_or("");
                emit_handle.coop_agent_finish(
                    message.id,
                    name,
                    role,
                    color,
                    model,
                    &message.content,
                    elapsed_ms,
                    error.is_some(),
                );
            }
            mint_core::coop::CoopEvent::Error { message, .. } => {
                emit_handle.push_notice(format!("Co-op error: {message}"));
            }
            _ => {}
        });

        let approve_handle = handle.clone();
        let approve_root = mint_core::coop::coop_workspace_root(
            &store,
            &room_id,
            request.workspace_path.as_deref(),
        );
        let policy = mint_core::approval_policy::ApprovalPolicy::new(
            &session.config,
            &approve_root,
            &mint_core::coop::coop_room_chat_id(&room_id),
        );
        let approve_lock = Arc::new(Mutex::new(()));
        let approve = Arc::new(
            move |agent: &mint_core::coop::CoopAgent,
                  _run_id: &str,
                  approval: &mint_core::AgentApproval| {
                mint_core::approval_policy::answer(Some(&policy), approval, |approval| {
                    tokio::task::block_in_place(|| {
                        let _serial = approve_lock.lock().unwrap_or_else(|e| e.into_inner());
                        approve_handle.push_notice(format!(
                            "Approval requested by {} (@{} · {})",
                            agent.name, agent.handle, agent.role
                        ));
                        crate::agent::tui_approval(&approve_handle, approval, &approve_root)
                    })
                })
            },
        );

        let cfg = session.config.clone();
        let run_chat_id = mint_core::coop::coop_room_chat_id(&room_id);
        let cancel_handle = handle.clone();
        let watcher_chat_id = run_chat_id.clone();
        let watcher = tokio::spawn(async move {
            loop {
                if cancel_handle.take_interrupted() {
                    mint_core::cancel_agent(&watcher_chat_id);
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            }
        });

        let task = tokio::spawn(async move {
            mint_core::coop::run_coop_turn(&cfg, &store, request, approve, emit).await
        });
        let result = terminal.drive_agent(handle, task).await;
        watcher.abort();
        handle.clear_coop_swarm();
        if let Ok(guard) = resolved_session_id.lock()
            && let Some(sid) = guard.as_ref()
        {
            session.active_coop_session = Some(sid.clone());
        }
        let queued = handle.take_queued();
        let draft = handle.draft();
        let force_send = handle.take_force_send();
        let error = match result {
            Ok(Ok(_)) => None,
            Ok(Err(e)) => Some(anyhow::anyhow!(e)),
            Err(e) => Some(e),
        };
        crate::TurnOutcome {
            queued,
            draft,
            force_send,
            error,
        }
    } else {
        let resolved_session_id: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let emit_session_id = resolved_session_id.clone();
        let emit = Arc::new(move |event: mint_core::coop::CoopEvent| match event {
            mint_core::coop::CoopEvent::RunStarted { session_id, .. } => {
                if let Ok(mut guard) = emit_session_id.lock() {
                    *guard = Some(session_id);
                }
            }
            mint_core::coop::CoopEvent::AgentFinished { message, .. } => {
                println!(
                    "\n[{} · {}]\n{}\n",
                    message.agent_name.as_deref().unwrap_or("Agent"),
                    message.agent_role.as_deref().unwrap_or("Agent"),
                    message.content
                );
            }
            mint_core::coop::CoopEvent::Error { message, .. } => {
                eprintln!("Co-op error: {message}");
            }
            _ => {}
        });
        let approve = Arc::new(
            |_agent: &mint_core::coop::CoopAgent,
             _run_id: &str,
             _approval: &mint_core::AgentApproval| {
                Ok(mint_core::ApprovalOutcome::Denied)
            },
        );
        let error = mint_core::coop::run_coop_turn(&session.config, &store, request, approve, emit)
            .await
            .err()
            .map(|e| anyhow::anyhow!(e));
        if let Ok(guard) = resolved_session_id.lock()
            && let Some(sid) = guard.as_ref()
        {
            session.active_coop_session = Some(sid.clone());
        }
        crate::TurnOutcome {
            error,
            ..Default::default()
        }
    }
}

fn apply_welcome_gradient(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut result = String::new();
    for &c in &chars {
        if c == ' ' {
            result.push(c);
            continue;
        }
        result.push_str(&format!(
            "{}{}{}",
            crate::terminal_theme::ANSI_ACCENT,
            c,
            crate::terminal_theme::ANSI_RESET
        ));
    }
    result
}
pub fn print_welcome_banner(config: &MintConfig) {
    let provider = &config.ai_provider;
    let model = active_model(provider, config);

    // Print startup banner
    let now = chrono::Local::now();
    let year = now.format("%Y").to_string().parse::<i32>().unwrap_or(2026) + 543;
    let date_time = format!(
        "{}/{:02}/{:02} {:02}:{:02}",
        now.format("%d"),
        now.format("%m"),
        year,
        now.format("%H"),
        now.format("%M")
    );
    let version = env!("CARGO_PKG_VERSION");
    let clean_provider_name = format_provider_display_name(provider, config);
    let line1_text = format!("[Mint] v{} | Active AI: {}", version, clean_provider_name);
    let line2_text = format!("{} • {}", date_time, model);

    let len1 = line1_text.chars().count();
    let len2 = line2_text.chars().count();
    let content_width = std::cmp::max(len1, len2);
    let border_len = content_width + 2;

    let (term_width, _) = crate::markdown::terminal_size_or_default();
    let term_width = term_width as usize;
    let ascii_width = 34;
    let spacing = 3;
    let box_width = border_len + 2;

    if term_width >= ascii_width + spacing + box_width {
        println!(
            "{}   {DIM}╭{}╮{RESET}",
            apply_welcome_gradient(" __  __ _       _    ___ _    ___ "),
            "─".repeat(border_len)
        );
        println!(
            "{}   {DIM}│{RESET} {MINT}[Mint]{RESET} v{} | Active AI: {}{} {DIM}│{RESET}",
            apply_welcome_gradient("|  \\/  (_)_ __ | |_ / __| |  |_ _|"),
            version,
            clean_provider_name,
            " ".repeat(content_width - len1)
        );
        println!(
            "{}   {DIM}│{RESET} {DIM}{}{}{RESET} {DIM}│{RESET}",
            apply_welcome_gradient("| |\\/| | | '_ \\|  _| (__| |__ | | "),
            line2_text,
            " ".repeat(content_width - len2)
        );
        println!(
            "{}   {DIM}╰{}╯{RESET}",
            apply_welcome_gradient("|_|  |_|_|_| |_|\\__|\\___|\\___|___|"),
            "─".repeat(border_len)
        );
    } else {
        println!("{DIM}╭{}╮{RESET}", "─".repeat(border_len));
        println!(
            "{DIM}│{RESET} {MINT}[Mint]{RESET} v{} | Active AI: {}{} {DIM}│{RESET}",
            version,
            clean_provider_name,
            " ".repeat(content_width - len1)
        );
        println!(
            "{DIM}│{RESET} {DIM}{}{}{RESET} {DIM}│{RESET}",
            line2_text,
            " ".repeat(content_width - len2)
        );
        println!("{DIM}╰{}╯{RESET}", "─".repeat(border_len));
        println!(
            "{}",
            apply_welcome_gradient(" __  __ _       _    ___ _    ___ ")
        );
        println!(
            "{}",
            apply_welcome_gradient("|  \\/  (_)_ __ | |_ / __| |  |_ _|")
        );
        println!(
            "{}",
            apply_welcome_gradient("| |\\/| | | '_ \\|  _| (__| |__ | | ")
        );
        println!(
            "{}",
            apply_welcome_gradient("|_|  |_|_|_| |_|\\__|\\___|\\___|___|")
        );
    }
}

/// Prompts kept for the interactive box's Up/Down recall, persisted across
/// sessions (the in-memory `InteractiveSession::history` used to start empty
/// every launch). Oldest first, capped at the last `PROMPT_HISTORY_LIMIT`,
/// stored as a JSON array next to the rest of Mint's config.
const PROMPT_HISTORY_LIMIT: usize = 100;

fn prompt_history_path() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("mint").join("prompt-history.json"))
}

fn trim_to_limit(list: &mut Vec<String>) {
    if list.len() > PROMPT_HISTORY_LIMIT {
        let overflow = list.len() - PROMPT_HISTORY_LIMIT;
        list.drain(0..overflow);
    }
}

fn load_prompt_history() -> Vec<String> {
    let Some(path) = prompt_history_path() else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut list: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
    trim_to_limit(&mut list);
    list
}

/// Append `line` to `history` (skipping an immediate duplicate and the
/// pure control commands `/exit` / `/quit`), cap it, and best-effort write
/// the whole list back to disk.
fn record_prompt(history: &mut Vec<String>, line: &str) {
    if matches!(line.trim(), "/exit" | "/quit") {
        return;
    }
    if history.last().map(String::as_str) == Some(line) {
        return;
    }
    history.push(line.to_owned());
    trim_to_limit(history);

    if let Some(path) = prompt_history_path()
        && let Ok(json) = serde_json::to_string(history)
    {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&path, json);
    }
}

fn print_turn_error(error: &anyhow::Error) {
    let err_str = error.to_string();
    if err_str.to_lowercase().contains("interrupted") {
        println!("{DIM}[Cancelled by user]{RESET}\n");
    } else {
        println!("{ERROR}Error:{RESET} {error}\n");
    }
}

pub async fn run_interactive_chat() -> Result<()> {
    run_interactive_chat_with_options(None, false, false).await
}

pub async fn run_interactive_chat_with_options(
    model_override: Option<String>,
    fast_mode: bool,
    plan_mode: bool,
) -> Result<()> {
    run_interactive_chat_with_session(model_override, fast_mode, plan_mode, None, true).await
}

pub async fn run_interactive_chat_with_session(
    model_override: Option<String>,
    fast_mode: bool,
    plan_mode: bool,
    resume_id: Option<String>,
    use_tui: bool,
) -> Result<()> {
    let mut config = mint_core::load_config()?;
    if let Some(ref m) = model_override {
        crate::apply_temporary_model_override(&mut config, m);
    }

    let current_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));

    let (chat_id, prompt_resume_at_start) = if let Some(rid) = resume_id {
        if rid == "__prompt__" {
            (mint_core::generate_cli_session_id(), true)
        } else {
            let trimmed = rid.trim().to_string();
            let candidate = if !trimmed.starts_with("cli::") && trimmed != mint_core::CHAT_CLI_ID {
                format!("cli::{trimmed}")
            } else {
                trimmed.clone()
            };
            if let Ok(memory) = mint_core::MemoryStore::open_default()
                && let Ok(sessions) = memory.list_chat_sessions()
                && sessions.iter().any(|s| s.id == candidate)
            {
                (candidate, false)
            } else {
                (trimmed, false)
            }
        }
    } else {
        (mint_core::generate_cli_session_id(), false)
    };

    let mut session = InteractiveSession {
        chat_id,
        config: config.clone(),
        current_dir: current_dir.clone(),
        fast_mode,
        plan_mode,
        pending_image: None,
        history: load_prompt_history(),
        jobs: BackgroundJobs::new(),
        active_coop_room: None,
        active_coop_session: None,
    };

    crate::companion_navigation::configure(&session.chat_id);

    let mut tui = if use_tui {
        match chat_tui::ChatTui::enter(&session.current_dir) {
            Ok(terminal) => {
                let state = chat_tui::ChatViewState::from_session(&session);
                let state = Arc::new(Mutex::new(state));
                let handle = chat_tui::ChatTui::handle(Arc::clone(&state));
                Some((terminal, state, handle))
            }
            Err(error) => {
                println!(
                    "{WARN}Could not start full-screen TUI: {error}. Using classic mode.{RESET}\n"
                );
                None
            }
        }
    } else {
        None
    };

    // Classic CLI prints short sync notices; the TUI consumes persisted turns
    // directly and must not accumulate an undrained notice queue.
    let mut classic_sync_started = false;
    if tui.is_none() {
        mint_core::live_sync::start_live_sync_poller(session.chat_id.clone());
        classic_sync_started = true;
    }

    if tui.is_none() {
        print_welcome_banner(&session.config);

        if let Ok(memory) = mint_core::MemoryStore::open_default() {
            let sessions = memory.list_chat_sessions().unwrap_or_default();
            if let Some(target) = sessions.iter().find(|s| s.id == session.chat_id) {
                println!(
                    "{MINT}●{RESET} Resumed session: {BOLD}{}{RESET} {DIM}({}){RESET}",
                    target.title, target.id
                );
                if let Ok(recent) = memory.get_session_preview(&session.chat_id, 2)
                    && let Some(last) = recent.first()
                {
                    let snippet = truncate_utf8(&last.user_text, 60);
                    println!("  {DIM}Last turn: {snippet}{RESET}");
                }
                println!();
            }
        }

        println!("Type naturally or /help for commands. F6: TUI. Ctrl+D exits.\n");
    }

    if prompt_resume_at_start {
        let mut ui: Box<dyn CommandUi> = match tui.as_mut() {
            Some((terminal, state, handle)) => {
                Box::new(FullScreenCommandUi::new(terminal, state, handle))
            }
            None => Box::new(ClassicCommandUi::new()),
        };
        match prompt_resume_session_picker_with_ui(
            ui.as_mut(),
            &session.current_dir,
            &session.chat_id,
        ) {
            Ok(Some(target_id)) => {
                session.chat_id = target_id.clone();
                crate::companion_navigation::set_chat(&session.chat_id);
                mint_core::live_sync::update_live_sync_chat_id(&session.chat_id);
                ui.reload_transcript(&session.chat_id, &session.current_dir);
                ui.push_notice(format!("Switched to session: {target_id}"));
            }
            Ok(None) => {
                ui.push_notice("Resume cancelled. Continuing with new session.");
            }
            Err(err) => {
                ui.push_notice(format!("Failed to load sessions: {err}"));
            }
        }
    }

    let needs_onboarding = session.config.api_key.is_empty()
        && session.config.anthropic_api_key.is_empty()
        && session.config.openai_api_key.is_empty()
        && session.config.opencode_api_key.is_empty()
        && session.config.openrouter_api_key.is_empty()
        && session.config.deepseek_api_key.is_empty()
        && session.config.hf_api_key.is_empty()
        && session.config.local_api_base_url.is_empty()
        && session.config.ollama_model.is_empty();

    if needs_onboarding && !prompt_resume_at_start {
        let mut ui: Box<dyn CommandUi> = match tui.as_mut() {
            Some((terminal, state, handle)) => {
                Box::new(FullScreenCommandUi::new(terminal, state, handle))
            }
            None => Box::new(ClassicCommandUi::new()),
        };
        let should_onboard = ui
            .prompt_confirm(
                "No AI provider configured yet. Run the onboarding wizard now?",
                true,
            )
            .unwrap_or(false);
        if should_onboard {
            let _ = ui.prompt_onboard(&mut session.config);
        }
    }

    let mut startup_update = crate::updater::get_cached_update_notice();
    let mut update_handle = if crate::updater::should_check_for_update() {
        Some(tokio::task::spawn_blocking(
            crate::updater::check_for_update_quietly,
        ))
    } else {
        None
    };

    // Offer the menu only at startup. A slow registry must not interrupt a
    // conversation later; its result will use the passive notice below.
    if startup_update.is_none()
        && let (Some((terminal, state, handle)), Some(check)) =
            (tui.as_mut(), update_handle.as_mut())
    {
        handle.set_status(vec!["Checking for updates…".into()]);
        if let Ok(state) = state.lock() {
            terminal.draw_state(&state)?;
        }
        let result = tokio::time::timeout(std::time::Duration::from_secs(2), check).await;
        handle.clear_status();
        if let Ok(result) = result {
            startup_update = result.ok().flatten();
            update_handle = None;
        }
    }

    let mut printed_update = false;
    if let Some((current, latest)) = startup_update {
        if let Some((terminal, _, handle)) = tui.as_mut() {
            match terminal.prompt_update(handle, &current, &latest)? {
                Some(0) => {
                    terminal.suspend();
                    match crate::updater::run(false, false, true) {
                        Ok(()) => return Ok(()),
                        Err(error) => {
                            terminal.resume()?;
                            handle.push_notice(format!(
                                "Update failed: {error}. Run `mint update --approve` to retry."
                            ));
                        }
                    }
                }
                Some(2) => {
                    if let Err(error) = crate::updater::skip_version(&latest) {
                        handle.push_notice(format!("Could not save skipped version: {error}"));
                    }
                }
                _ => {}
            }
        } else {
            crate::updater::print_update_notice(&current, &latest);
        }
        printed_update = true;
    }

    // Follow-up messages typed while an agent turn is still running (into the
    // queueing box `agent::run_code_agent_with_options` keeps on screen) come
    // back out via `run_code_agent_with_saved_image`'s return value. They're
    // queued here and drained before prompting for new input, so a message
    // typed mid-turn is dispatched automatically instead of being lost.
    let mut pending_inputs: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    // The box's in-progress, not-yet-submitted text at the moment the previous
    // turn ended (see `run_code_agent_with_saved_image`'s `draft_out`) —
    // reappears as the next `read_line_interactive` call's starting text
    // instead of being discarded. `None` once consumed until a new turn
    // leaves something unsent behind again.
    let mut pending_draft: Option<String> = None;

    loop {
        if let Some(handle) = update_handle.take() {
            if handle.is_finished() {
                if let Ok(Some((current, latest))) = handle.await
                    && !printed_update
                {
                    if let Some((_, _, handle)) = tui.as_mut() {
                        handle.push_notice(crate::updater::format_tui_update_notice(
                            &current, &latest,
                        ));
                    } else {
                        crate::updater::print_update_notice(&current, &latest);
                    }
                    printed_update = true;
                }
            } else {
                update_handle = Some(handle);
            }
        }
        mint_core::approval_policy::refresh(&mut session.config);
        if let Some((terminal, state, _)) = tui.as_mut() {
            if let Ok(mut state) = state.lock() {
                state.sync_session(&session);
            }
            terminal.resume()?;
        }

        let path_str = format_workspace_with_branch(&session.current_dir);
        let model_str = active_model(&session.config.ai_provider, &session.config).to_owned();

        let mode = std::cell::Cell::new(TurnMode::of(&session));
        let query_str = if let Some(queued) = pending_inputs.pop_front() {
            if let Some((_, state, _)) = tui.as_ref()
                && !queued.trim_start().starts_with('/')
                && let Ok(guard) = state.lock()
                && let Some(uri) = guard.pasted_images.collect_for_text(&queued)
            {
                if let Some(ref mut current) = session.pending_image {
                    current.push(' ');
                    current.push_str(&uri);
                } else {
                    session.pending_image = Some(uri);
                }
            }
            if tui.is_none() {
                let (term_width, _) = crate::markdown::terminal_size_or_default();
                let echo_divider = format!(
                    "{DIM}{}{RESET}",
                    "─".repeat((term_width as usize).saturating_sub(2))
                );
                println!("{echo_divider}");
                println!("  {BLUE}You ›{RESET} {}", queued);
                println!("{echo_divider}");
            }
            queued
        } else if let Some(input) = if let Some((terminal, state, _)) = tui.as_mut() {
            let input = terminal.read_input(state)?;
            if let Ok(state) = state.lock() {
                mode.set(state.mode);
            }
            input
        } else {
            read_line_interactive(
                &session.config.ai_provider,
                &model_str,
                &path_str,
                &session.current_dir,
                &session.history,
                &session.jobs,
                &mode,
                pending_draft.take().unwrap_or_default().as_str(),
            )?
        } {
            session.plan_mode = mode.get().plan;
            mint_core::approval_policy::refresh(&mut session.config);
            if let Some(uri) = input.pasted_image
                && !input.text.trim_start().starts_with('/')
            {
                if let Some(ref mut current) = session.pending_image {
                    current.push(' ');
                    current.push_str(&uri);
                } else {
                    session.pending_image = Some(uri);
                }
            }
            if input.switch_mode {
                let target = if tui.is_some() { "Classic CLI" } else { "TUI" };
                let choices = [
                    ChoiceItem::new("Stay in current mode", "stay"),
                    ChoiceItem::new(format!("Switch to {target}"), "switch"),
                ];
                let mut ui: Box<dyn CommandUi> = match tui.as_mut() {
                    Some((terminal, state, handle)) => {
                        Box::new(FullScreenCommandUi::new(terminal, state, handle))
                    }
                    None => Box::new(ClassicCommandUi::new()),
                };
                let confirmed = ui.prompt_choice(
                    "Switch CLI interface?",
                    &format!("Change to {target}?"),
                    &choices,
                )? == Some(1);
                drop(ui);
                if !confirmed {
                    if tui.is_none() {
                        pending_draft = Some(input.text);
                    }
                    continue;
                }
                pending_draft = Some(input.text);
                if let Some((mut terminal, _, _)) = tui.take() {
                    terminal.suspend();
                    let _ = mint_core::live_sync::take_live_sync_notices();
                    if !classic_sync_started {
                        mint_core::live_sync::start_live_sync_poller(session.chat_id.clone());
                        classic_sync_started = true;
                    }
                    println!("{MINT}Switched to Classic CLI. Press F6 for TUI.{RESET}");
                } else {
                    match chat_tui::ChatTui::enter(&session.current_dir) {
                        Ok(terminal) => {
                            let mut state = chat_tui::ChatViewState::from_session(&session);
                            state.set_draft(pending_draft.take().unwrap_or_default());
                            let state = Arc::new(Mutex::new(state));
                            let handle = chat_tui::ChatTui::handle(Arc::clone(&state));
                            tui = Some((terminal, state, handle));
                        }
                        Err(error) => println!("{WARN}Could not start TUI: {error}.{RESET}"),
                    }
                }
                continue;
            }
            let text = input.text.trim().to_owned();
            if text.is_empty() {
                continue;
            }
            text
        } else {
            if let Some((terminal, _, _)) = tui.as_mut() {
                terminal.suspend();
            }
            print_exit_message(&session);
            break;
        };

        if let Some((_, state, _)) = tui.as_mut()
            && let Ok(mut state) = state.lock()
        {
            state.push_user(query_str.clone());
        }

        record_prompt(&mut session.history, &query_str);

        // An `@servername` mention anywhere in the query (picked from the
        // composer's `@` suggestions, or hand-typed) restricts this turn's
        // mcp_tool/mcp_list_tools calls to that one configured server —
        // mirrors the GUI composer's `@` mention picker.
        let pinned_mcp_server = mint_core::list_mcp_servers().ok().and_then(|servers| {
            query_str
                .split_whitespace()
                .find_map(|word| word.strip_prefix('@'))
                .filter(|name| servers.contains_key(*name))
                .map(str::to_owned)
        });

        if query_str.starts_with('$') {
            let (skill_word, task_part) = query_str
                .split_once(char::is_whitespace)
                .map(|(s, t)| (s, t.trim()))
                .unwrap_or((&query_str, ""));

            let skill_name = skill_word.trim_start_matches('$').to_lowercase();
            let skill_entries = load_available_skill_entries(&session.current_dir);
            let skill_opt = skill_entries
                .into_iter()
                .find(|entry| entry.skill.name.to_lowercase() == skill_name);

            if let Some(entry) = skill_opt {
                let skill = entry.skill;
                let location_label = match entry.location {
                    mint_core::skill_inventory::SkillLocation::Workspace => "Workspace",
                    mint_core::skill_inventory::SkillLocation::Global => "Global",
                    mint_core::skill_inventory::SkillLocation::Database => "Taught",
                };
                let mut ui: Box<dyn CommandUi> = match tui.as_mut() {
                    Some((terminal, state, handle)) => {
                        Box::new(FullScreenCommandUi::new(terminal, state, handle))
                    }
                    None => Box::new(ClassicCommandUi::new()),
                };

                let description = skill.description.as_deref().unwrap_or("");
                let approved = ui
                    .prompt_skill_activation(
                        &skill,
                        location_label,
                        (!task_part.is_empty()).then_some(task_part),
                        Some(&session.current_dir),
                    )
                    .unwrap_or(false);

                if approved {
                    let final_task = if task_part.is_empty() {
                        let input = ui
                            .prompt_text(
                                &format!("Task for {}", skill.name),
                                "Describe what this skill should do",
                                None,
                            )
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                        let input = input.trim().to_owned();
                        if input.is_empty() {
                            ui.push_notice("Cancelled: task cannot be empty");
                            continue;
                        }
                        input
                    } else {
                        task_part.to_owned()
                    };

                    let task_with_skill = format!(
                        "=== ACTIVATED SKILL: {} ===\n\
                         Description: {}\nPath: {}\nRead this skill file through read_file before using it.\n\
                         ===========================\n\n\
                         Task: {}",
                        skill.name, description, skill.source_path, final_task
                    );

                    let short_path = chat_tui::format_skill_display_path(
                        &skill.source_path,
                        Some(&session.current_dir),
                    );
                    let notice = if short_path.is_empty() {
                        format!(
                            "{MINT}✦ Skill activated:{RESET} {} {DIM}[{location_label}]{RESET}",
                            skill.name
                        )
                    } else {
                        format!(
                            "{MINT}✦ Skill activated:{RESET} {} {DIM}[{location_label}] · {short_path}{RESET}",
                            skill.name
                        )
                    };
                    ui.push_notice(notice);
                    drop(ui);

                    let outcome = run_interactive_agent_turn(
                        task_with_skill,
                        &mut session,
                        pinned_mcp_server.clone(),
                        &mut tui,
                        &mut pending_inputs,
                    )
                    .await;
                    apply_turn_outcome(outcome, &mut pending_inputs, &mut pending_draft, &tui);
                } else {
                    ui.push_notice(format!("{DIM}Skill '{}' cancelled{RESET}", skill.name));
                }
            } else {
                let mut ui: Box<dyn CommandUi> = match tui.as_mut() {
                    Some((terminal, state, handle)) => {
                        Box::new(FullScreenCommandUi::new(terminal, state, handle))
                    }
                    None => Box::new(ClassicCommandUi::new()),
                };
                ui.push_notice(format!("Skill '{skill_name}' not found"));
            }
            continue;
        }

        // Run slash-command router via unified CommandUi abstraction.
        let mut ui: Box<dyn CommandUi> = match tui.as_mut() {
            Some((terminal, state, handle)) => {
                Box::new(FullScreenCommandUi::new(terminal, state, handle))
            }
            None => Box::new(ClassicCommandUi::new()),
        };
        let slash_result = handle_slash_command(&mut session, ui.as_mut(), &query_str).await;
        drop(ui);

        match slash_result {
            Some(SlashResult::Handled) => continue,
            Some(SlashResult::Exit) => {
                let _ = stop_cli_voice_recording();
                print_exit_message(&session);
                break;
            }
            Some(SlashResult::ForwardToAgent(task)) => {
                println!();
                let outcome = run_interactive_agent_turn(
                    task,
                    &mut session,
                    pinned_mcp_server.clone(),
                    &mut tui,
                    &mut pending_inputs,
                )
                .await;
                apply_turn_outcome(outcome, &mut pending_inputs, &mut pending_draft, &tui);
                continue;
            }
            None => {} // Not a slash command, fall through
        }

        // If currently inside a Co-op room (/co-op), route non-slash messages to the Co-op team runtime.
        if let Some(room_id) = session.active_coop_room.clone() {
            let outcome = run_interactive_coop_turn(
                query_str,
                room_id,
                &mut session,
                &mut tui,
                &mut pending_inputs,
            )
            .await;
            apply_turn_outcome(outcome, &mut pending_inputs, &mut pending_draft, &tui);
            continue;
        }

        // Regular agent loop (handles both chat and coding).
        // Note: /code is fully handled by handle_slash_command above
        // (its "/code" arm always returns Some(...)), so no separate
        // "/code " fallback is needed here.
        let outcome = run_interactive_agent_turn(
            query_str,
            &mut session,
            pinned_mcp_server.clone(),
            &mut tui,
            &mut pending_inputs,
        )
        .await;
        apply_turn_outcome(outcome, &mut pending_inputs, &mut pending_draft, &tui);
    }

    Ok(())
}
pub fn print_exit_message(session: &InteractiveSession) {
    println!("\n{MINT}──────────────── Mint session closed ────────────────{RESET}");
    let clean_provider = format_provider_display_name(&session.config.ai_provider, &session.config);
    println!(
        "{DIM}Provider:{RESET} {} {DIM}• Model:{RESET} {}",
        clean_provider,
        active_model(&session.config.ai_provider, &session.config)
    );
    println!(
        "{DIM}Workspace:{RESET} {}",
        format_workspace_with_branch(&session.current_dir)
    );
    let has_history = if let Ok(memory) = MemoryStore::open_default() {
        memory
            .recent_interactions_for_chat(&session.chat_id, 1)
            .map(|rows| !rows.is_empty())
            .unwrap_or(false)
    } else {
        false
    };

    if has_history {
        println!("\n{DIM}Resume this session with:{RESET}");
        println!("{BOLD}mint --resume {}{RESET}\n", session.chat_id);
    } else {
        println!();
    }
    println!("{DIM}Saved config stays available for the next Mint run.{RESET}");
    println!("{MINT}See you next time.{RESET}\n");
}
pub fn copy_dir_all(src: impl AsRef<Path>, dst: impl AsRef<Path>) -> std::io::Result<()> {
    fs::create_dir_all(&dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_dir_all(entry.path(), dst.as_ref().join(entry.file_name()))?;
        } else {
            fs::copy(entry.path(), dst.as_ref().join(entry.file_name()))?;
        }
    }
    Ok(())
}
pub fn load_available_skill_entries(
    current_dir: &Path,
) -> Vec<mint_core::skill_inventory::AvailableSkill> {
    let memory = MemoryStore::open_default().unwrap_or_else(|_| {
        MemoryStore::open(std::env::temp_dir().join(format!(
            "mint-fallback-memory-{}.sqlite",
            std::process::id()
        )))
    });
    mint_core::skill_inventory::list_available_skills(&memory, Some(current_dir))
        .unwrap_or_default()
}

pub fn load_all_available_skills(current_dir: &Path) -> Vec<mint_core::LearnedSkill> {
    load_available_skill_entries(current_dir)
        .into_iter()
        .map(|entry| entry.skill)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_truncate_utf8_multibyte_safety() {
        let thai_input = "'/home/pheem49/vscode/Project/Mint-CLI/Release_Note.md'สรุปไฟล์นี้ให้หน่อย";
        for len in 1..=thai_input.chars().count() + 5 {
            let truncated = truncate_utf8(thai_input, len);
            assert!(!truncated.is_empty());
        }
    }

    #[test]
    fn apply_turn_outcome_force_send_dispatches_queue_despite_interrupt_error() {
        let mut pending_inputs = std::collections::VecDeque::new();
        let mut pending_draft = None;
        let outcome = crate::TurnOutcome {
            queued: vec!["เสร็จยังอะ".into()],
            draft: Some("partial".into()),
            force_send: true,
            error: Some(anyhow::anyhow!("interrupted by user (Esc / Ctrl+C)")),
        };
        apply_turn_outcome(outcome, &mut pending_inputs, &mut pending_draft, &None);
        assert_eq!(
            pending_inputs.into_iter().collect::<Vec<_>>(),
            vec!["เสร็จยังอะ"]
        );
        assert_eq!(pending_draft.as_deref(), Some("partial"));
    }

    #[test]
    fn apply_turn_outcome_normal_interrupt_restores_queue_instead_of_dropping() {
        let mut pending_inputs = std::collections::VecDeque::new();
        let mut pending_draft = None;
        let outcome = crate::TurnOutcome {
            queued: vec!["เสร็จยังอะ".into()],
            draft: Some("draft".into()),
            force_send: false,
            error: Some(anyhow::anyhow!("interrupted by user (Esc / Ctrl+C)")),
        };
        apply_turn_outcome(outcome, &mut pending_inputs, &mut pending_draft, &None);
        assert!(
            pending_inputs.is_empty(),
            "Esc should not auto-send queued items"
        );
        assert_eq!(pending_draft.as_deref(), Some("เสร็จยังอะ\ndraft"));
    }
}
