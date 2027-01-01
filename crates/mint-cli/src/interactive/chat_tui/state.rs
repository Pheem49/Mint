//! ChatViewState, TuiHandle, composer editing, tool progress, and SQLite transcript sync.
use super::*;
use crate::interactive::TurnMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SwarmUiStatus {
    Running,
    Success,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UserPromptAnchor {
    pub(super) start_line: usize,
    pub(super) end_line: usize,
    pub(super) preview: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ActivityToggleAnchor {
    pub(super) line: usize,
    pub(super) group_key: usize,
}

#[derive(Debug, Clone)]
pub(super) struct TurnActivityGroup {
    pub(super) key: usize,
    pub(super) entry_indices: Vec<usize>,
    pub(super) summary_label: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SwarmAgentUiState {
    pub label: String,
    pub profile: String,
    pub task: String,
    pub current_action: Option<String>,
    pub status: SwarmUiStatus,
    pub started_at: std::time::Instant,
    pub finished_elapsed_ms: Option<u64>,
    pub summary_preview: Option<String>,
}

pub(super) fn clip_text(text: &str, width: usize) -> String {
    super::format::truncate_to_width(text, width)
}

pub(super) fn format_subagent_tool_action(action: &str, input: &serde_json::Value) -> String {
    super::tool_activity::ToolActivity::subagent_action_summary(action, input)
}

#[derive(Debug, Default)]
pub(crate) struct ChatViewState {
    pub(crate) transcript: Vec<TranscriptEntry>,
    pub(crate) swarm_agents: Vec<SwarmAgentUiState>,
    pub(crate) worktree_tasks: Vec<mint_core::BackgroundTaskRecord>,
    pub(super) chat_id: String,
    pub(super) mods: Vec<serde_json::Value>,
    pub(super) mods_open: bool,
    pub(super) mod_focus: usize,
    pub(super) mod_input: Option<(String, String)>,
    pub(super) sync_cursor: i64,
    pub(super) last_interaction_id: i64,
    pub(super) composer: Vec<char>,
    pub(super) collapsed_pastes: Vec<CollapsedPaste>,
    pub(super) expanded_paste: Option<std::ops::Range<usize>>,
    pub(super) cursor: usize,
    pub(super) history: Vec<String>,
    pub(super) history_index: Option<usize>,
    pub(super) draft_before_history: Vec<char>,
    pub(super) slash_selected: usize,
    pub(super) status: Vec<String>,
    pub(super) model: String,
    pub(super) thinking_status: String,
    pub(super) provider: String,
    pub(super) workspace: String,
    pub(super) current_dir: std::path::PathBuf,
    pub(crate) mode: TurnMode,
    pub(super) scroll_from_bottom: usize,
    pub(super) selection_mode: bool,
    pub(super) selection_anchor: usize,
    pub(super) selection_head: usize,
    pub(super) notice: Option<(String, std::time::Instant)>,
    pub(super) editing_turn: Option<(i64, usize)>,
    pub(super) dialog: Option<DialogState>,
    pub(super) thought_modal: Option<ThoughtModalState>,
    pub(super) thoughts: Vec<ThinkingSegment>,
    pub(super) tools: Vec<super::tool_activity::ToolActivity>,
    pub(super) tool_viewer: Option<usize>,
    pub(super) mintlet_face: super::watermark::MintletFace,
    pub(crate) queued_items: Vec<String>,
    pub(crate) pasted_images: super::super::PastedImages,
    pub(super) hovered_queue_action: Option<QueueTrayAction>,
    pub(crate) theme: crate::terminal_theme::TuiTheme,
    pub(super) assistant_pacer: Option<crate::agent::ProgressiveMarkdownPacer>,
    pub(super) active_assistant_entry: Option<usize>,
    pub(super) active_plan_entry: Option<usize>,
    pub(super) pending_post_assistant_notices: Vec<String>,
    pub(super) last_assistant_tick: Option<std::time::Instant>,
    pub(super) expanded_activity_groups: std::collections::BTreeSet<usize>,
    pub(super) hovered_activity_group: Option<usize>,
    pub(crate) active_coop_banner: Option<String>,
    pub(crate) active_coop_context: Option<CoopViewContext>,
    pub(crate) coop_panel_hidden: bool,
    pub(crate) coop_hover_action: Option<CoopUiAction>,
    pub(super) active_coop_entries: std::collections::HashMap<i64, usize>,
    pub(crate) coop_mentions: Vec<(String, String)>,
}

pub(crate) fn format_coop_speaker_header(
    agent_name: &str,
    agent_role: &str,
    model: &str,
) -> String {
    if model.trim().is_empty() {
        format!("{agent_name} · {agent_role}")
    } else {
        format!("{agent_name} · {agent_role} · {model}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QueueTrayAction {
    SendNow,
    Drop,
}

#[derive(Clone, Debug)]
pub(crate) struct TuiHandle {
    pub(crate) state: Arc<Mutex<ChatViewState>>,
    pub(super) interrupted: Arc<AtomicBool>,
    pub(super) force_send: Arc<AtomicBool>,
    pub(super) queued: Arc<Mutex<Vec<String>>>,
}

impl TuiHandle {
    pub fn tool_progress(&self, progress: &mint_core::AgentProgress) {
        if let Ok(mut state) = self.state.lock() {
            state.record_tool_progress(progress);
        }
    }

    pub fn set_coop_banner(&self, banner: Option<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.active_coop_banner = banner;
            if state.active_coop_banner.is_none() {
                state.active_coop_context = None;
            }
            state.active_coop_entries.clear();
        }
    }

    pub fn set_coop_context(&self, ctx: Option<CoopViewContext>) {
        if let Ok(mut state) = self.state.lock() {
            if ctx.is_some() {
                state.coop_panel_hidden = false;
            }
            state.coop_hover_action = None;
            state.active_coop_context = ctx;
            state.active_coop_entries.clear();
        }
    }

    pub fn set_coop_session_title(&self, title: impl Into<String>) {
        if let Ok(mut state) = self.state.lock()
            && let Some(ctx) = state.active_coop_context.as_mut()
        {
            ctx.session_title = title.into();
        }
    }

    pub fn set_coop_mentions(&self, mentions: Vec<(String, String)>) {
        if let Ok(mut state) = self.state.lock() {
            state.coop_mentions = mentions;
        }
    }

    pub fn push_coop_message(&self, header: String, color_hex: &str, content: String) {
        if let Ok(mut state) = self.state.lock() {
            let color = super::transcript::parse_hex_color(color_hex);
            state
                .transcript
                .push(TranscriptEntry::new_coop_agent(header, color, content));
            state.scroll_from_bottom = 0;
        }
    }

    pub fn coop_agent_start(
        &self,
        message_id: i64,
        agent_name: &str,
        agent_role: &str,
        color_hex: &str,
        model: &str,
    ) {
        if let Ok(mut state) = self.state.lock() {
            let color = super::transcript::parse_hex_color(color_hex);
            let header = format_coop_speaker_header(agent_name, agent_role, model);
            let idx = state.transcript.len();
            state
                .transcript
                .push(TranscriptEntry::new_coop_agent(header, color, "Working…"));
            state.active_coop_entries.insert(message_id, idx);
            state.swarm_agents.push(SwarmAgentUiState {
                label: agent_name.to_string(),
                profile: agent_role.to_string(),
                task: model.to_string(),
                current_action: Some("thinking".to_string()),
                status: SwarmUiStatus::Running,
                started_at: std::time::Instant::now(),
                finished_elapsed_ms: None,
                summary_preview: None,
            });
            state.scroll_from_bottom = 0;
        }
    }

    pub fn coop_agent_chunk(&self, message_id: i64, delta: &str) {
        if delta.is_empty() {
            return;
        }
        if let Ok(mut state) = self.state.lock()
            && let Some(&idx) = state.active_coop_entries.get(&message_id)
            && let Some(existing) = state.transcript.get(idx)
        {
            let speaker_header = existing.speaker_header.clone();
            let mut next_text = if existing.text == "Working…" {
                String::new()
            } else {
                existing.text.clone()
            };
            next_text.push_str(delta);
            let mut updated = TranscriptEntry::new(TranscriptRole::Assistant, next_text);
            updated.speaker_header = speaker_header;
            state.transcript[idx] = updated;
        }
    }

    pub fn coop_agent_progress(&self, agent_name: &str, progress: &mint_core::AgentProgress) {
        if let Ok(mut state) = self.state.lock()
            && let Some(row) = state
                .swarm_agents
                .iter_mut()
                .rev()
                .find(|s| s.label == agent_name && s.status == SwarmUiStatus::Running)
        {
            match progress {
                mint_core::AgentProgress::ToolStart { action, input, .. } => {
                    row.current_action = Some(format_subagent_tool_action(action, input));
                }
                mint_core::AgentProgress::ToolEnd { .. } => {
                    row.current_action = Some("synthesizing".to_string());
                }
                _ => {}
            }
        }
    }

    pub fn coop_agent_finish(
        &self,
        message_id: i64,
        agent_name: &str,
        agent_role: &str,
        color_hex: &str,
        model: &str,
        content: &str,
        elapsed_ms: u64,
        failed: bool,
    ) {
        if let Ok(mut state) = self.state.lock() {
            let color = super::transcript::parse_hex_color(color_hex);
            let header = format_coop_speaker_header(agent_name, agent_role, model);
            let updated = TranscriptEntry::new_coop_agent(header, color, content);
            if let Some(idx) = state.active_coop_entries.remove(&message_id)
                && idx < state.transcript.len()
            {
                state.transcript[idx] = updated;
            } else {
                state.transcript.push(updated);
            }
            if let Some(row) = state
                .swarm_agents
                .iter_mut()
                .rev()
                .find(|s| s.label == agent_name && s.status == SwarmUiStatus::Running)
            {
                row.status = if failed {
                    SwarmUiStatus::Failed
                } else {
                    SwarmUiStatus::Success
                };
                row.finished_elapsed_ms = Some(elapsed_ms);
                row.current_action = None;
            }
        }
    }

    pub fn clear_coop_swarm(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.swarm_agents.clear();
            state.active_coop_entries.clear();
        }
    }

    pub fn record_tool_diff(&self, action: &str, path: &str, diff: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.record_tool_diff(action, path, diff);
        }
    }

    pub fn reset_thoughts(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.finish_live_thought();
            state.thought_modal = None;
        }
    }

    pub fn append_thought_delta(&self, id: &str, delta: &str, elapsed: std::time::Duration) {
        if delta.is_empty() {
            return;
        }
        if let Ok(mut state) = self.state.lock() {
            if let Some(thought) = state.thoughts.last_mut()
                && thought.id.as_deref() == Some(id)
                && thought.updated_at.is_some()
            {
                thought.text.push_str(delta);
                thought.elapsed = elapsed.max(thought.elapsed());
                thought.updated_at = Some(std::time::Instant::now());
            } else {
                state.finish_live_thought();
                state.thoughts.push(ThinkingSegment {
                    id: Some(id.to_owned()),
                    text: delta.to_owned(),
                    elapsed,
                    elapsed_known: true,
                    updated_at: Some(std::time::Instant::now()),
                });
            }
            state.refresh_thought_modal();
        }
    }

    pub fn finish_thought(&self, id: Option<&str>, text: &str, elapsed: std::time::Duration) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(thought) = state.thoughts.last_mut()
                && thought.updated_at.is_some()
                && (id.is_none() || thought.id.as_deref() == id)
            {
                if !text.trim().is_empty() {
                    thought.text = text.to_owned();
                }
                thought.elapsed = elapsed;
                thought.updated_at = None;
            } else if let Some(thought) = state.thoughts.last_mut()
                && thought.updated_at.is_none()
                && id.is_some()
                && thought.id.as_deref() == id
            {
                if !text.trim().is_empty() && !thought.text.contains(text.trim()) {
                    if thought.text.trim().is_empty() {
                        thought.text = text.to_owned();
                    } else {
                        thought.text = format!("{}\n\n{}", thought.text, text.trim());
                    }
                }
                thought.elapsed = elapsed.max(thought.elapsed);
                state.refresh_thought_modal();
                return;
            } else if !text.trim().is_empty() {
                // Close any in-flight live thought segment without emitting a separate
                // duplicate "Thought · Xs (Ctrl+T to view)" notice before our own notice.
                if let Some(live) = state.thoughts.last_mut()
                    && live.updated_at.is_some()
                {
                    live.elapsed = live.elapsed();
                    live.updated_at = None;
                }
                state.thoughts.push(ThinkingSegment {
                    id: id.map(str::to_owned),
                    text: text.to_owned(),
                    elapsed,
                    elapsed_known: true,
                    updated_at: None,
                });
            } else {
                state.finish_live_thought();
                return;
            }
            state.push_notice(format!(
                "Thought · {} (Ctrl+T to view)",
                super::format_thought_elapsed(elapsed)
            ));
            state.refresh_thought_modal();
        }
    }

    pub fn set_status(&self, lines: Vec<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.status = lines;
        }
    }
    pub fn clear_status(&self) {
        self.set_status(Vec::new());
    }
    pub fn push_notice(&self, text: impl Into<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.push_notice(text);
        }
    }
    pub fn push_activity_notice(&self, text: impl Into<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.push_activity_notice(text);
        }
    }
    pub fn append_assistant_delta(&self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        if let Ok(mut state) = self.state.lock() {
            state.append_assistant_delta(delta);
        }
    }
    pub fn begin_assistant_reveal(&self, summary: String, post_notices: Vec<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.begin_assistant_reveal(summary, post_notices);
        }
    }
    pub fn push_command(&self, text: impl Into<String>) {
        if let Ok(mut state) = self.state.lock() {
            state
                .transcript
                .push(TranscriptEntry::new(TranscriptRole::Command, text));
            state.scroll_from_bottom = 0;
        }
    }
    pub fn push_release_notes(&self, text: impl Into<String>) {
        if let Ok(mut state) = self.state.lock() {
            state
                .transcript
                .push(TranscriptEntry::new(TranscriptRole::ReleaseNotes, text));
            state.scroll_from_bottom = 0;
        }
    }
    pub fn push_plan(&self, text: impl Into<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.push_plan(text);
        }
    }
    pub fn set_plan_mode(&self, enabled: bool) {
        if let Ok(mut state) = self.state.lock() {
            state.mode.plan = enabled;
        }
    }
    #[allow(dead_code)]
    pub fn push_system(&self, text: impl Into<String>) {
        if let Ok(mut state) = self.state.lock() {
            state
                .transcript
                .push(TranscriptEntry::new(TranscriptRole::System, text));
            state.scroll_from_bottom = 0;
        }
    }
    pub fn set_notice(&self, text: impl Into<String>) {
        if let Ok(mut state) = self.state.lock() {
            state.set_notice(text);
        }
    }
    pub fn take_interrupted(&self) -> bool {
        self.interrupted.swap(false, Ordering::Relaxed)
    }
    pub fn request_force_send(&self) {
        self.force_send.store(true, Ordering::Relaxed);
        self.interrupted.store(true, Ordering::Relaxed);
    }
    pub fn take_force_send(&self) -> bool {
        self.force_send.swap(false, Ordering::Relaxed)
    }
    pub fn seed_queued(&self, items: impl IntoIterator<Item = String>) {
        if let Ok(mut queued) = self.queued.lock() {
            queued.extend(items);
            let snapshot = queued.clone();
            drop(queued);
            if let Ok(mut state) = self.state.lock() {
                state.queued_items = snapshot;
            }
        }
    }
    pub fn take_queued(&self) -> Vec<String> {
        self.queued
            .lock()
            .map(|mut queued| std::mem::take(&mut *queued))
            .unwrap_or_default()
    }
    pub fn restore_queued_to_composer(&self, queued: &[String]) {
        if let Ok(mut state) = self.state.lock() {
            state.restore_queued_to_composer(queued);
        }
    }
    pub fn draft(&self) -> Option<String> {
        self.state
            .lock()
            .ok()
            .and_then(|state| (!state.composer.is_empty()).then(|| state.composer_text()))
    }
    pub fn choose(
        &self,
        title: impl Into<String>,
        body: impl Into<String>,
        options: Vec<String>,
    ) -> Option<usize> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = self.state.lock() {
            state.dialog = Some(DialogState::new_choice(title, body, options, None, reply));
        } else {
            return None;
        }
        match response.recv() {
            Ok(DialogAnswer::Choice(choice)) => Some(choice),
            _ => None,
        }
    }
    pub fn review_plan_popup(&self, plan: &str) -> (Option<usize>, String) {
        let (title, _) = super::extract_plan_title_and_summary(plan);
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = self.state.lock() {
            state.dialog = Some(DialogState::new_plan_popup(plan, reply));
        } else {
            return (None, title);
        }
        let choice = match response.recv() {
            Ok(DialogAnswer::Choice(choice)) => Some(choice),
            _ => None,
        };
        (choice, title)
    }
    #[allow(dead_code)]
    pub fn choose_many(
        &self,
        title: impl Into<String>,
        body: impl Into<String>,
        options: Vec<String>,
    ) -> Vec<usize> {
        let (reply, response) = mpsc::channel();
        let checked = vec![false; options.len()];
        if let Ok(mut state) = self.state.lock() {
            state.dialog = Some(DialogState::new_choice(
                title,
                body,
                options,
                Some(checked),
                reply,
            ));
        } else {
            return Vec::new();
        }
        match response.recv() {
            Ok(DialogAnswer::Choices(choices)) => choices,
            _ => Vec::new(),
        }
    }
    pub fn prompt_text(&self, title: impl Into<String>, body: impl Into<String>) -> Option<String> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = self.state.lock() {
            state.dialog = Some(DialogState::new_text(title, body, reply));
        } else {
            return None;
        }
        match response.recv() {
            Ok(DialogAnswer::Text(text)) if !text.trim().is_empty() => Some(text),
            _ => None,
        }
    }
    pub fn prompt_ask_user(&self, questions: Vec<mint_core::AskUserQuestion>) -> Option<String> {
        let (reply, response) = mpsc::channel();
        if let Ok(mut state) = self.state.lock() {
            state.dialog = Some(DialogState::new_ask_user_popup(questions, reply));
        } else {
            return None;
        }
        match response.recv() {
            Ok(DialogAnswer::Text(text)) if !text.trim().is_empty() => Some(text),
            _ => None,
        }
    }
}

impl ChatViewState {
    pub(super) fn record_tool_progress(
        &mut self,
        progress: &mint_core::AgentProgress,
    ) -> Option<usize> {
        use mint_core::AgentProgress;
        match progress {
            AgentProgress::SubagentStarted {
                subagent,
                profile,
                task,
                ..
            } => {
                if let Some(existing) = self.swarm_agents.iter_mut().find(|a| a.label == *subagent)
                {
                    existing.profile = profile.clone();
                    existing.task = task.clone();
                    existing.status = SwarmUiStatus::Running;
                    existing.started_at = std::time::Instant::now();
                } else {
                    self.swarm_agents.push(SwarmAgentUiState {
                        label: subagent.clone(),
                        profile: profile.clone(),
                        task: task.clone(),
                        current_action: None,
                        status: SwarmUiStatus::Running,
                        started_at: std::time::Instant::now(),
                        finished_elapsed_ms: None,
                        summary_preview: None,
                    });
                }
                let call_id = Some(format!("subagent:{subagent}"));
                let action = "subagent_spawn".to_string();
                let input = serde_json::json!({
                    "subagent": subagent,
                    "profile": profile,
                    "task": task,
                });
                let entry = if let Some(idx) = self.active_assistant_entry
                    && idx <= self.transcript.len()
                {
                    self.transcript
                        .insert(idx, TranscriptEntry::new(TranscriptRole::Notice, ""));
                    self.active_assistant_entry = Some(idx + 1);
                    if let Some(plan_idx) = &mut self.active_plan_entry
                        && *plan_idx >= idx
                    {
                        *plan_idx += 1;
                    }
                    for tool in &mut self.tools {
                        if tool.entry >= idx {
                            tool.entry += 1;
                        }
                    }
                    idx
                } else {
                    let entry = self.transcript.len();
                    self.transcript
                        .push(TranscriptEntry::new(TranscriptRole::Notice, ""));
                    entry
                };
                self.tools.push(super::tool_activity::ToolActivity {
                    entry,
                    call_id,
                    action,
                    input,
                    subagent: None,
                    started: std::time::Instant::now(),
                    elapsed: None,
                    result: None,
                    status: None,
                    diff: None,
                });
                let index = self.tools.len() - 1;
                self.refresh_tool_card(index);
                return Some(index);
            }
            AgentProgress::SubagentFinished {
                subagent,
                status,
                elapsed_ms,
                summary_preview,
                ..
            } => {
                let ui_status = if status == "failed" {
                    SwarmUiStatus::Failed
                } else {
                    SwarmUiStatus::Success
                };
                if let Some(existing) = self.swarm_agents.iter_mut().find(|a| a.label == *subagent)
                {
                    existing.status = ui_status;
                    existing.finished_elapsed_ms = Some(*elapsed_ms);
                    if !summary_preview.is_empty() {
                        existing.summary_preview = Some(summary_preview.clone());
                    }
                } else {
                    self.swarm_agents.push(SwarmAgentUiState {
                        label: subagent.clone(),
                        profile: String::new(),
                        task: String::new(),
                        current_action: None,
                        status: ui_status,
                        started_at: std::time::Instant::now(),
                        finished_elapsed_ms: Some(*elapsed_ms),
                        summary_preview: if summary_preview.is_empty() {
                            None
                        } else {
                            Some(summary_preview.clone())
                        },
                    });
                }
                let expected_call_id = format!("subagent:{subagent}");
                let active_match = self.tools.iter().position(|t| {
                    t.action == "subagent_spawn"
                        && t.running()
                        && t.call_id.as_deref() == Some(expected_call_id.as_str())
                });
                let fallback_match = active_match.or_else(|| {
                    self.tools.iter().rposition(|t| {
                        t.action == "subagent_spawn"
                            && t.call_id.as_deref() == Some(expected_call_id.as_str())
                    })
                });
                if let Some(index) = fallback_match {
                    let tool_status = if status == "failed" {
                        Some(mint_core::integrations::mcp_result::ToolStatus::Failed)
                    } else {
                        Some(mint_core::integrations::mcp_result::ToolStatus::Success)
                    };
                    let result_text = if summary_preview.is_empty() {
                        format!("Subagent {subagent} {status}")
                    } else {
                        summary_preview.clone()
                    };
                    self.tools[index].finish(&result_text, tool_status);
                    self.tools[index].elapsed = Some(std::time::Duration::from_millis(*elapsed_ms));
                    self.refresh_tool_card(index);
                    if self.tool_viewer == Some(index) {
                        self.refresh_tool_viewer(false);
                    }
                    return Some(index);
                }
                return None;
            }
            AgentProgress::ThinkingDelta {
                subagent: Some(agent_label),
                elapsed_ms,
                ..
            } => {
                if let Some(agent) = self
                    .swarm_agents
                    .iter_mut()
                    .find(|a| a.label == *agent_label)
                {
                    let secs = (*elapsed_ms / 1000).max(1);
                    agent.current_action = Some(format!("Thinking · {}", elapsed_text(secs)));
                }
                return None;
            }
            AgentProgress::ExtendedThinking {
                subagent: Some(agent_label),
                elapsed_ms,
                ..
            } => {
                if let Some(agent) = self
                    .swarm_agents
                    .iter_mut()
                    .find(|a| a.label == *agent_label)
                {
                    let secs = (elapsed_ms.unwrap_or(0) / 1000).max(1);
                    agent.current_action = Some(format!("Thought · {}", elapsed_text(secs)));
                }
                return None;
            }
            AgentProgress::ToolStart {
                subagent: Some(agent_label),
                action,
                input,
                ..
            } => {
                if let Some(agent) = self
                    .swarm_agents
                    .iter_mut()
                    .find(|a| a.label == *agent_label)
                {
                    agent.current_action = Some(format_subagent_tool_action(action, input));
                }
                return None;
            }
            AgentProgress::ToolEnd {
                subagent: Some(_), ..
            } => {
                return None;
            }
            AgentProgress::PlanUpdated { plan } => {
                self.upsert_active_plan_card(plan);
                return None;
            }
            _ => {}
        }
        let (call_id, action, input, subagent, end) = match progress {
            AgentProgress::ToolStart {
                call_id,
                action,
                input,
                subagent,
            } => (call_id, action, input, subagent, None),
            AgentProgress::ToolEnd {
                call_id,
                action,
                input,
                subagent,
                result,
                status,
                elapsed_ms,
            } => (
                call_id,
                action,
                input,
                subagent,
                Some((result, status, elapsed_ms)),
            ),
            _ => return None,
        };
        if action == "exit_plan_mode" {
            return None;
        }
        let existing = self.tools.iter().position(|tool| {
            (end.is_some() || call_id.is_some())
                && tool.running()
                && tool.matches(call_id.as_deref(), action, input, subagent.as_deref())
        });
        let index = existing.unwrap_or_else(|| {
            let entry = if let Some(idx) = self.active_assistant_entry
                && idx <= self.transcript.len()
            {
                self.transcript
                    .insert(idx, TranscriptEntry::new(TranscriptRole::Notice, ""));
                self.active_assistant_entry = Some(idx + 1);
                if let Some(plan_idx) = &mut self.active_plan_entry
                    && *plan_idx >= idx
                {
                    *plan_idx += 1;
                }
                for tool in &mut self.tools {
                    if tool.entry >= idx {
                        tool.entry += 1;
                    }
                }
                idx
            } else {
                let entry = self.transcript.len();
                self.transcript
                    .push(TranscriptEntry::new(TranscriptRole::Notice, ""));
                entry
            };
            self.tools.push(super::tool_activity::ToolActivity {
                entry,
                call_id: call_id.clone(),
                action: action.clone(),
                input: input.clone(),
                subagent: subagent.clone(),
                started: std::time::Instant::now(),
                elapsed: None,
                result: None,
                status: None,
                diff: None,
            });
            self.tools.len() - 1
        });
        if let Some((result, status, elapsed_ms)) = end {
            if input.as_object().is_some_and(|o| !o.is_empty()) {
                self.tools[index].input = input.clone();
            }
            self.tools[index].finish(result, status.clone());
            if let Some(elapsed_ms) = elapsed_ms {
                self.tools[index].elapsed = Some(std::time::Duration::from_millis(*elapsed_ms));
            }
        }
        self.refresh_tool_card(index);
        if self.tool_viewer == Some(index) {
            self.refresh_tool_viewer(false);
        }
        Some(index)
    }

    pub(super) fn record_tool_diff(&mut self, action: &str, path: &str, diff: &str) {
        let index = self
            .tools
            .iter()
            .rposition(|tool| {
                tool.running()
                    && (tool.action == action
                        || (action == "skill_write"
                            && matches!(tool.action.as_str(), "apply_patch" | "write_file")))
                    && tool.subject() == path
            })
            .or_else(|| {
                self.tools.iter().rposition(|tool| {
                    tool.running()
                        && (tool.action == action
                            || (action == "skill_write"
                                && matches!(tool.action.as_str(), "apply_patch" | "write_file")))
                })
            });
        if let Some(index) = index {
            self.tools[index].diff = Some(diff.to_owned());
            self.refresh_tool_card(index);
            if self.tool_viewer == Some(index) {
                self.refresh_tool_viewer(false);
            }
        }
    }

    pub(super) fn refresh_tool_card(&mut self, index: usize) {
        let (default_width, _) = crate::markdown::terminal_size_or_default();
        let tokens = crate::terminal_theme::theme_tokens(self.theme);
        let tool = &self.tools[index];
        let lines = tool.lines_with_theme(default_width, tokens);
        let unclipped_lines = tool.lines_with_theme(u16::MAX, tokens);
        let plain: Vec<String> = unclipped_lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect();
        if let Some(entry) = self.transcript.get_mut(tool.entry) {
            *entry = TranscriptEntry {
                role: TranscriptRole::Notice,
                text: plain.join("\n"),
                rendered_lines: lines,
                plain_lines: plain,
                rendered_width: default_width,
                speaker_header: None,
                collapsible_activity: true,
                plan_progress: None,
            };
        }
    }

    pub(super) fn finish_running_tools(&mut self) {
        for index in 0..self.tools.len() {
            if self.tools[index].running() {
                self.tools[index].finish(
                    "Interrupted before a result was received.",
                    Some(mint_core::integrations::mcp_result::ToolStatus::Cancelled),
                );
                self.refresh_tool_card(index);
            }
        }
        if self.tool_viewer.is_some() {
            self.refresh_tool_viewer(false);
        }
    }

    pub(super) fn refresh_tool_viewer(&mut self, reset_scroll: bool) {
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| !dialog.is_tool_details())
        {
            self.tool_viewer = None;
            return;
        }
        let Some(index) = self.tool_viewer else {
            return;
        };
        let Some(tool) = self.tools.get(index) else {
            return;
        };
        let body = tool.details();
        if let Some(dialog) = self.dialog.as_mut() {
            dialog.title = format!("Tool details · {}/{}", index + 1, self.tools.len());
            dialog.body = body;
            if reset_scroll {
                dialog.body_scroll = 0;
            }
        } else {
            let (reply, _) = mpsc::channel();
            self.dialog = Some(DialogState::new_tool_details(
                format!("Tool details · {}/{}", index + 1, self.tools.len()),
                body,
                reply,
            ));
        }
    }

    pub(super) fn handle_tool_key(&mut self, key: event::KeyEvent) -> bool {
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| !dialog.is_tool_details())
        {
            self.tool_viewer = None;
            return false;
        }
        use event::{KeyCode, KeyModifiers};
        if self.dialog.is_none() {
            self.tool_viewer = None;
        }
        let toggle =
            key.code == KeyCode::Char('o') && key.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(index) = self.tool_viewer {
            if toggle || key.code == KeyCode::Esc {
                self.tool_viewer = None;
                self.dialog = None;
                return true;
            }
            if matches!(key.code, KeyCode::Tab | KeyCode::BackTab) {
                self.tool_viewer = Some(if key.code == KeyCode::Tab {
                    (index + 1) % self.tools.len()
                } else {
                    (index + self.tools.len() - 1) % self.tools.len()
                });
                self.refresh_tool_viewer(true);
                return true;
            }
        } else if toggle && self.dialog.is_none() && self.thought_modal.is_none() {
            if self.tools.is_empty() {
                self.set_notice("No tool activity recorded yet");
            } else {
                let target = self.preferred_tool_viewer_index();
                self.tool_viewer = Some(target);
                self.refresh_tool_viewer(true);
            }
            return true;
        }
        false
    }

    pub(super) fn preferred_tool_viewer_index(&self) -> usize {
        let has_recent_sources = self.transcript.iter().rev().take(6).any(|entry| {
            entry.text.starts_with("Sources:\n") || entry.text.contains("Ctrl+O view web_search")
        });

        if has_recent_sources {
            if let Some(pos) = self
                .tools
                .iter()
                .rposition(|tool| tool.action == "web_search")
            {
                return pos;
            }
        }
        self.tools.len() - 1
    }

    pub fn from_session(session: &InteractiveSession) -> Self {
        let mut state = Self {
            model: active_model(&session.config.ai_provider, &session.config).to_owned(),
            thinking_status: format_thinking_status(&session.config),
            provider: format_provider_display_name(&session.config.ai_provider, &session.config),
            workspace: format_workspace_with_branch(&session.current_dir),
            current_dir: session.current_dir.clone(),
            theme: crate::terminal_theme::TuiTheme::from_config(&session.config.tui_theme),
            mode: TurnMode::of(session),
            history: session.history.clone(),
            ..Self::default()
        };
        state.reload_transcript(&session.chat_id, &session.current_dir);
        state
    }
    pub fn set_draft(&mut self, draft: String) {
        self.composer = normalize_prompt_newlines(&draft).chars().collect();
        self.collapsed_pastes.clear();
        self.expanded_paste = None;
        self.cursor = self.composer.len();
    }
    pub(super) fn composer_text(&self) -> String {
        self.composer_text_range(0..self.composer.len())
    }
    pub(super) fn composer_text_range(&self, range: std::ops::Range<usize>) -> String {
        let mut text = String::new();
        let mut start = range.start;
        for paste in self
            .collapsed_pastes
            .iter()
            .filter(|paste| paste.range.start >= range.start && paste.range.end <= range.end)
        {
            text.extend(self.composer[start..paste.range.start].iter());
            text.push_str(&paste.text);
            start = paste.range.end;
        }
        text.extend(self.composer[start..range.end].iter());
        text
    }
    pub(super) fn take_prompt(&mut self) -> String {
        let text = self.composer_text();
        self.composer.clear();
        self.collapsed_pastes.clear();
        self.expanded_paste = None;
        self.cursor = 0;
        text
    }
    /// Inserts an image data URI as an `[Image #N]` placeholder at the cursor,
    /// preserving any image entries already referenced by `queued_items`.
    pub(super) fn paste_image_uri(&mut self, uri: String) {
        let mut image_draft = self.composer.clone();
        let cursor = self.cursor;
        let mut end = cursor;
        let reserved = self.queued_items.join("\n");
        self.pasted_images
            .insert_with_reserved(&mut image_draft, &mut end, uri, &reserved);
        self.replace_composer(
            cursor..cursor,
            &image_draft[cursor..end].iter().collect::<String>(),
        );
        self.set_notice("Image attached");
    }
    pub(super) fn paste_clipboard_image(&mut self) -> bool {
        if let Ok(Some(uri)) = crate::image::read_clipboard_image() {
            self.paste_image_uri(uri);
            true
        } else {
            self.set_notice("No image found in clipboard");
            false
        }
    }
    pub(crate) fn restore_queued_to_composer(&mut self, queued: &[String]) {
        if queued.is_empty() {
            return;
        }
        let mut combined = queued.join("\n");
        let existing = self.composer_text();
        if !existing.is_empty() {
            combined.push('\n');
            combined.push_str(&existing);
        }
        let len = self.composer.len();
        self.replace_composer(0..len, &combined);
    }
    pub(super) fn open_paste(&mut self) -> bool {
        let Some(index) = self
            .collapsed_pastes
            .iter()
            .enumerate()
            .min_by_key(|(_, paste)| {
                if self.cursor < paste.range.start {
                    paste.range.start - self.cursor
                } else {
                    self.cursor.saturating_sub(paste.range.end)
                }
            })
            .map(|(index, _)| index)
        else {
            return false;
        };
        self.expand_paste(index);
        true
    }
    pub(super) fn expand_paste(&mut self, index: usize) {
        let paste = self.collapsed_pastes.remove(index);
        let start = paste.range.start;
        self.replace_composer(paste.range, &paste.text);
        self.expanded_paste = Some(start..self.cursor);
        self.cursor = start;
    }
    pub(super) fn toggle_paste(&mut self) {
        if let Some(range) = self.expanded_paste.take() {
            let text = self.composer_text_range(range.clone());
            let start = range.start;
            let badge = format!("[Pasted Content {} chars]", text.chars().count());
            self.replace_composer(range, &badge);
            self.collapsed_pastes.push(CollapsedPaste {
                range: start..self.cursor,
                text,
            });
            self.collapsed_pastes.sort_by_key(|paste| paste.range.start);
        } else {
            self.open_paste();
        }
    }
    pub(super) fn replace_composer(&mut self, mut range: std::ops::Range<usize>, text: &str) {
        // Badges are atomic. Deleting any part removes the attached paste;
        // inserting inside one opens it before editing the actual text.
        if range.is_empty() {
            if let Some(index) = self
                .collapsed_pastes
                .iter()
                .position(|paste| range.start > paste.range.start && range.start < paste.range.end)
            {
                self.expand_paste(index);
                range = self.cursor..self.cursor;
            }
        } else {
            for paste in &self.collapsed_pastes {
                if range.start < paste.range.end && range.end > paste.range.start {
                    range.start = range.start.min(paste.range.start);
                    range.end = range.end.max(paste.range.end);
                }
            }
        }
        let start = range.start;
        let removed = range.end - start;
        let added = text.chars().count();
        self.collapsed_pastes.retain_mut(|paste| {
            if start < paste.range.end && range.end > paste.range.start {
                return false;
            }
            if paste.range.start >= range.end {
                paste.range.start = paste.range.start - removed + added;
                paste.range.end = paste.range.end - removed + added;
            }
            true
        });
        // Keep the open block's bounds attached to edits, including insertions
        // at either edge. Fully deleting it must also remove the F2 target.
        if let Some(open) = self.expanded_paste.as_mut() {
            if !range.is_empty() && start <= open.start && range.end >= open.end {
                self.expanded_paste = None;
            } else {
                if open.start > range.end || (!range.is_empty() && open.start == range.end) {
                    open.start = open.start - removed + added;
                } else if open.start >= start {
                    open.start = start;
                }
                if open.end >= range.end {
                    open.end = open.end - removed + added;
                } else if open.end >= start {
                    open.end = start + added;
                }
            }
        }
        self.composer.splice(range, text.chars());
        self.cursor = start + added;
        self.slash_selected = 0;
    }
    pub(super) fn edit_composer_key(&mut self, key: event::KeyEvent) -> bool {
        use event::{KeyCode, KeyModifiers};
        match key.code {
            KeyCode::F(2) => {
                self.toggle_paste();
            }
            KeyCode::Left => {
                self.cursor = self
                    .collapsed_pastes
                    .iter()
                    .find(|paste| self.cursor > paste.range.start && self.cursor <= paste.range.end)
                    .map_or(self.cursor.saturating_sub(1), |paste| paste.range.start);
            }
            KeyCode::Right => {
                self.cursor = self
                    .collapsed_pastes
                    .iter()
                    .find(|paste| self.cursor >= paste.range.start && self.cursor < paste.range.end)
                    .map_or((self.cursor + 1).min(self.composer.len()), |paste| {
                        paste.range.end
                    });
            }
            KeyCode::Backspace if self.cursor > 0 => {
                let range =
                    super::super::image_placeholder_range_at(&self.composer, self.cursor - 1)
                        .unwrap_or(self.cursor - 1..self.cursor);
                self.replace_composer(range, "");
            }
            KeyCode::Delete if self.cursor < self.composer.len() => {
                let range = super::super::image_placeholder_range_at(&self.composer, self.cursor)
                    .unwrap_or(self.cursor..self.cursor + 1);
                self.replace_composer(range, "");
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::ALT) => {
                self.replace_composer(self.cursor..self.cursor, "\n");
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if self.active_notice().is_some_and(|notice| {
                    !notice.starts_with("Terminal too small") && !notice.starts_with("[Mode: Edit")
                }) {
                    self.clear_notice();
                }
                self.replace_composer(self.cursor..self.cursor, &character.to_string());
            }
            _ => return false,
        }
        true
    }
    pub(super) fn insert_paste(&mut self, text: &str) {
        let text = normalize_prompt_newlines(text);
        if let Some(index) = self
            .collapsed_pastes
            .iter()
            .position(|paste| self.cursor > paste.range.start && self.cursor < paste.range.end)
        {
            self.expand_paste(index);
        }
        let cursor = self.cursor.min(self.composer.len());
        if text.lines().count() > 6 {
            let badge = format!("[Pasted Content {} chars]", text.chars().count());
            self.replace_composer(cursor..cursor, &badge);
            self.collapsed_pastes.push(CollapsedPaste {
                range: cursor..self.cursor,
                text: text.clone(),
            });
            self.collapsed_pastes.sort_by_key(|paste| paste.range.start);
        } else {
            self.replace_composer(cursor..cursor, &text);
        }
        self.slash_selected = 0;
    }
    pub(super) fn composer_width(&self, area: Rect) -> usize {
        let (main, _) = mod_layout(
            area,
            self.mods_open && self.dialog.is_none() && self.thought_modal.is_none(),
        );
        main.width.saturating_sub(4).max(1) as usize
    }
    pub(super) fn navigate_composer(&mut self, key: event::KeyEvent, row_width: usize) -> bool {
        use event::{KeyCode, KeyModifiers};
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return false;
        }
        // Honor the transcript's visible End shortcut before draft navigation.
        if key.code == KeyCode::End && self.scroll_from_bottom > 0 {
            self.scroll_from_bottom = 0;
            return true;
        }
        if self.composer.is_empty() {
            return false;
        }
        let (rows, row, col) = wrap_input_visual_into_rows(&self.composer, row_width, self.cursor);
        let target_row = match key.code {
            KeyCode::Up if rows.len() > 1 => row.saturating_sub(1),
            KeyCode::Down if rows.len() > 1 => (row + 1).min(rows.len() - 1),
            KeyCode::Home | KeyCode::End => row,
            _ => return false,
        };
        let start = input_row_start(&self.composer, &rows, target_row);
        let target: Vec<char> = rows[target_row].chars().collect();
        self.cursor = match key.code {
            KeyCode::Home => start,
            KeyCode::End => start + target.len(),
            _ => {
                let column = UnicodeWidthStr::width(
                    rows[row].chars().take(col).collect::<String>().as_str(),
                );
                let mut width = 0;
                let mut count = 0;
                for character in target {
                    let next = UnicodeWidthStr::width(character.to_string().as_str());
                    if width + next > column {
                        break;
                    }
                    width += next;
                    count += 1;
                }
                start + count
            }
        };
        true
    }
    pub fn reload_transcript(&mut self, chat_id: &str, workspace: &Path) {
        if self.chat_id != chat_id || self.current_dir != workspace {
            self.stop_mods();
        }
        if let Ok(memory) = mint_core::MemoryStore::open_default() {
            self.reload_transcript_with(&memory, chat_id, workspace);
        } else {
            self.chat_id = chat_id.to_owned();
            self.transcript.clear();
            self.tools.clear();
            if self
                .dialog
                .as_ref()
                .is_some_and(|dialog| dialog.is_tool_details())
            {
                self.dialog = None;
            }
            self.thoughts.clear();
            self.thought_modal = None;
            self.tool_viewer = None;
            self.assistant_pacer = None;
            self.active_assistant_entry = None;
            self.active_plan_entry = None;
            self.pending_post_assistant_notices.clear();
            self.last_interaction_id = 0;
            self.sync_cursor = 0;
        }
    }

    pub(super) fn push_saved_activity(
        &mut self,
        activity: Option<&serde_json::Value>,
        turn_status: &str,
    ) -> Vec<(String, String)> {
        let mut sources = Vec::new();
        let Some(events) = activity.and_then(serde_json::Value::as_array) else {
            return sources;
        };
        self.active_plan_entry = None;
        let first_tool = self.tools.len();
        for value in events {
            let Ok(event) = serde_json::from_value::<mint_core::AgentProgress>(value.clone())
            else {
                continue;
            };
            // In-flight external turns use the shared-sync placeholder until a terminal snapshot arrives.
            if !matches!(turn_status, "running" | "queued") {
                match &event {
                    mint_core::AgentProgress::ToolStart { action, .. } => {
                        if action != "exit_plan_mode" {
                            self.record_tool_progress(&event);
                        }
                    }
                    mint_core::AgentProgress::ToolEnd {
                        action,
                        input,
                        result,
                        ..
                    } => {
                        if action == "exit_plan_mode" {
                            let plan_str = input
                                .get("plan")
                                .and_then(|p| p.as_str())
                                .or_else(|| value["data"]["input"]["plan"].as_str());
                            if let Some(plan) = plan_str {
                                if !plan.trim().is_empty() {
                                    self.push_plan(plan);
                                }
                            }
                        } else {
                            if let Some(index) = self.record_tool_progress(&event) {
                                self.tools[index].elapsed = value["data"]["elapsed_ms"]
                                    .as_u64()
                                    .or_else(|| value["data"]["elapsedMs"].as_u64())
                                    .map(std::time::Duration::from_millis);
                                self.refresh_tool_card(index);
                            }
                            if action == "web_search"
                                && !result.starts_with("Web search error:")
                                && result != "No web search results found."
                            {
                                sources.extend(crate::agent::parse_web_search_sources(result));
                            }
                        }
                    }
                    mint_core::AgentProgress::SubagentStarted { .. }
                    | mint_core::AgentProgress::SubagentFinished { .. } => {
                        self.record_tool_progress(&event);
                    }
                    mint_core::AgentProgress::ExtendedThinking {
                        id,
                        thought,
                        elapsed_ms,
                        subagent: None,
                    } if !thought.trim().is_empty() => {
                        self.thoughts.push(ThinkingSegment {
                            id: id.clone(),
                            text: thought.clone(),
                            elapsed: std::time::Duration::from_millis(elapsed_ms.unwrap_or(0)),
                            elapsed_known: elapsed_ms.is_some(),
                            updated_at: None,
                        });
                        let elapsed = self.thoughts.last().unwrap().elapsed_label();
                        self.push_notice(format!("Thought · {elapsed} (Ctrl+T to view)"));
                    }
                    mint_core::AgentProgress::Thought {
                        thought,
                        subagent: None,
                    } if !thought.trim().is_empty() => {
                        if mint_core::orchestration::is_internal_cot(thought) {
                            self.thoughts.push(ThinkingSegment {
                                id: None,
                                text: thought.clone(),
                                elapsed: std::time::Duration::ZERO,
                                elapsed_known: false,
                                updated_at: None,
                            });
                            self.push_notice("Thought · time unavailable (Ctrl+T to view)");
                        } else {
                            self.push_activity_notice(thought.clone());
                        }
                    }
                    mint_core::AgentProgress::RunCompleted { summary } => {
                        self.push_notice(crate::agent::run_summary_lines(summary).join("\n"));
                    }
                    mint_core::AgentProgress::PlanUpdated { plan } => {
                        self.upsert_active_plan_card(plan);
                    }
                    _ => {}
                }
            }
            // Suppress redundant ExecutionUpdate notices in TUI (handled by ToolActivity cards)
            if !matches!(event, mint_core::AgentProgress::ExecutionUpdate { .. }) {
                if let Some(notes) = crate::agent::mcp_progress_notes(&event) {
                    for note in notes {
                        self.push_activity_notice(note);
                    }
                }
            }
        }
        for index in first_tool..self.tools.len() {
            if self.tools[index].running() {
                self.tools[index].finish(
                    "Interrupted before a result was recorded.",
                    Some(mint_core::integrations::mcp_result::ToolStatus::Cancelled),
                );
                self.tools[index].elapsed = None;
                self.refresh_tool_card(index);
            }
        }
        sources
    }

    pub(super) fn append_interaction_row(&mut self, row: &mint_core::InteractionMemory) {
        let user_display = format_user_transcript_text(&row.user_text);
        self.transcript
            .push(TranscriptEntry::new(TranscriptRole::User, user_display));
        // A turn still running elsewhere has only part of its activity saved; it
        // is added in full when the turn ends (`refresh_shared_transcript_with`).
        let sources = if matches!(row.status.as_str(), "queued" | "running") {
            Vec::new()
        } else {
            self.push_saved_activity(row.agent_activity.as_ref(), &row.status)
        };
        match row.status.as_str() {
            "completed" => {
                self.transcript.push(TranscriptEntry::new(
                    TranscriptRole::Assistant,
                    &row.ai_text,
                ));
                if !sources.is_empty() {
                    let text = crate::agent::format_tui_web_sources(
                        &sources,
                        crate::agent::MAX_TUI_WEB_SOURCES,
                    );
                    if !text.is_empty() {
                        self.transcript
                            .push(TranscriptEntry::new(TranscriptRole::Notice, text));
                    }
                }
            }
            "queued" => self.transcript.push(TranscriptEntry::new(
                TranscriptRole::Notice,
                "Queued for this session…",
            )),
            "running" => self.transcript.push(TranscriptEntry::new(
                TranscriptRole::Notice,
                "Mint is responding…",
            )),
            "failed" => {
                let text = if !row.ai_text.trim().is_empty() {
                    row.ai_text.trim().to_string()
                } else {
                    "This turn failed. Send it again to retry.".to_string()
                };
                self.transcript
                    .push(TranscriptEntry::new(TranscriptRole::Notice, text));
            }
            _ => self.transcript.push(TranscriptEntry::new(
                TranscriptRole::Notice,
                "This turn was interrupted. Send it again to retry.",
            )),
        }
    }

    pub fn reload_transcript_with(
        &mut self,
        memory: &mint_core::MemoryStore,
        chat_id: &str,
        workspace: &Path,
    ) {
        if self.chat_id != chat_id || self.current_dir != workspace {
            self.stop_mods();
        }
        self.chat_id = chat_id.to_owned();
        self.transcript.clear();
        self.tools.clear();
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.is_tool_details())
        {
            self.dialog = None;
        }
        self.thoughts.clear();
        self.thought_modal = None;
        self.tool_viewer = None;
        self.assistant_pacer = None;
        self.active_assistant_entry = None;
        self.active_plan_entry = None;
        self.pending_post_assistant_notices.clear();
        let scoped = mint_core::scoped_chat_id(chat_id, Some(&workspace.to_string_lossy()));
        self.sync_cursor = memory.latest_conversation_sequence(&scoped).unwrap_or(0);
        if let Ok(rows) = memory.interactions_for_chat(&scoped) {
            self.last_interaction_id = rows.last().map(|row| row.id).unwrap_or(0);
            for row in &rows {
                self.append_interaction_row(row);
            }
        } else {
            self.last_interaction_id = 0;
        }
    }

    pub fn advance_sync_cursor(&mut self) {
        if let Ok(memory) = mint_core::MemoryStore::open_default() {
            self.advance_sync_cursor_with(&memory);
        }
    }

    pub fn advance_sync_cursor_with(&mut self, memory: &mint_core::MemoryStore) {
        if self.chat_id.is_empty() {
            return;
        }
        let scoped =
            mint_core::scoped_chat_id(&self.chat_id, Some(&self.current_dir.to_string_lossy()));
        if let Ok(seq) = memory.latest_conversation_sequence(&scoped) {
            self.sync_cursor = seq;
        }
        if let Ok(rows) = memory.interactions_for_chat(&scoped) {
            if let Some(last) = rows.last() {
                self.last_interaction_id = last.id;
            }
        }
    }

    pub(super) fn refresh_shared_transcript(&mut self) -> bool {
        if self.chat_id.is_empty() {
            return false;
        }
        let Ok(memory) = mint_core::MemoryStore::open_default() else {
            return false;
        };
        self.refresh_shared_transcript_with(&memory)
    }

    pub fn refresh_shared_transcript_with(&mut self, memory: &mint_core::MemoryStore) -> bool {
        if self.chat_id.is_empty() {
            return false;
        }
        let scoped =
            mint_core::scoped_chat_id(&self.chat_id, Some(&self.current_dir.to_string_lossy()));
        let Ok(changes) = memory.conversation_changes(&scoped, self.sync_cursor, 200) else {
            return false;
        };
        if changes.changes.is_empty() {
            return false;
        }

        // If any interaction was deleted (e.g. /clear on Web or Desktop), do a full reload.
        if changes
            .changes
            .iter()
            .any(|change| change.interaction.is_none())
        {
            let chat_id = self.chat_id.clone();
            let workspace = self.current_dir.clone();
            self.reload_transcript_with(memory, &chat_id, &workspace);
            return true;
        }

        let mut changed = false;
        for change in &changes.changes {
            let Some(row) = &change.interaction else {
                continue;
            };
            if row.id > self.last_interaction_id {
                // Incoming new interaction from an external client (Web/Desktop)
                self.append_interaction_row(row);
                self.last_interaction_id = row.id;
                changed = true;
            } else if row.id == self.last_interaction_id {
                // Status update for an external interaction that was previously queued/running
                if row.status == "completed" {
                    let mut append = false;
                    if let Some(last) = self.transcript.last() {
                        if last.role == TranscriptRole::Notice
                            && (last.text.starts_with("Mint is responding")
                                || last.text.starts_with("Queued for this session"))
                        {
                            self.transcript.pop();
                            append = true;
                        } else if last.role != TranscriptRole::Assistant {
                            append = true;
                        }
                    }
                    if append {
                        let sources =
                            self.push_saved_activity(row.agent_activity.as_ref(), &row.status);
                        self.transcript.push(TranscriptEntry::new(
                            TranscriptRole::Assistant,
                            &row.ai_text,
                        ));
                        if !sources.is_empty() {
                            let text = crate::agent::format_tui_web_sources(
                                &sources,
                                crate::agent::MAX_TUI_WEB_SOURCES,
                            );
                            if !text.is_empty() {
                                self.transcript
                                    .push(TranscriptEntry::new(TranscriptRole::Notice, text));
                            }
                        }
                        changed = true;
                    }
                } else if row.status == "running" {
                    if let Some(last) = self.transcript.last_mut() {
                        if last.role == TranscriptRole::Notice
                            && last.text.starts_with("Queued for this session")
                        {
                            *last =
                                TranscriptEntry::new(TranscriptRole::Notice, "Mint is responding…");
                            changed = true;
                        }
                    }
                } else if matches!(row.status.as_str(), "failed" | "interrupted") {
                    let msg = if row.status == "failed" {
                        if !row.ai_text.trim().is_empty() {
                            row.ai_text.trim().to_string()
                        } else {
                            "This turn failed. Send it again to retry.".to_string()
                        }
                    } else {
                        "This turn was interrupted. Send it again to retry.".to_string()
                    };
                    if let Some(last) = self.transcript.last_mut() {
                        if last.role == TranscriptRole::Notice
                            && (last.text.starts_with("Mint is responding")
                                || last.text.starts_with("Queued for this session"))
                        {
                            *last = TranscriptEntry::new(TranscriptRole::Notice, msg);
                            changed = true;
                            self.push_saved_activity(row.agent_activity.as_ref(), &row.status);
                        }
                    }
                }
            }
        }

        self.sync_cursor = changes.cursor;
        changed
    }
    pub fn push_user(&mut self, text: String) {
        self.flush_assistant_reveal();
        self.transcript
            .push(TranscriptEntry::new(TranscriptRole::User, text));
        self.scroll_from_bottom = 0;
        self.swarm_agents.clear();
        self.active_plan_entry = None;
    }
    fn format_plan_checklist_card(plan: &mint_core::ActivePlan) -> String {
        if plan.tasks.is_empty() {
            return String::new();
        }
        let completed = plan
            .tasks
            .iter()
            .filter(|task| task.status == "completed")
            .count();
        let total = plan.tasks.len();
        let percent = (completed * 100) / total;
        let objective = if plan.objective.trim().is_empty() {
            "Implementation Plan"
        } else {
            plan.objective.trim()
        };
        let mut lines = Vec::with_capacity(plan.tasks.len() + 1);
        lines.push(format!(
            "{}📋 Plan: {}{} \x1b[90m· {completed}/{total} ({percent}%)\x1b[0m",
            crate::terminal_theme::ANSI_ACCENT_BOLD,
            objective,
            crate::terminal_theme::ANSI_RESET
        ));
        for task in &plan.tasks {
            let mark = match task.status.as_str() {
                "completed" => "\x1b[32m[✓]\x1b[0m",
                "in_progress" => "\x1b[33m[>]\x1b[0m",
                "failed" => "\x1b[31m[✗]\x1b[0m",
                _ => "\x1b[90m[ ]\x1b[0m",
            };
            lines.push(format!("  {} {}", mark, task.title));
        }
        lines.join("\n")
    }
    pub(super) fn upsert_active_plan_card(&mut self, plan: &mint_core::ActivePlan) {
        let text = Self::format_plan_checklist_card(plan);
        if text.is_empty() {
            return;
        }
        let mut entry = TranscriptEntry::new(TranscriptRole::Notice, text);
        let completed = plan
            .tasks
            .iter()
            .filter(|task| task.status == "completed")
            .count();
        entry.plan_progress = Some((completed, plan.tasks.len()));
        // A finished plan folds with the turn; open tasks stay in view.
        entry.collapsible_activity = completed == plan.tasks.len();
        if let Some(idx) = self.active_plan_entry
            && idx < self.transcript.len()
        {
            self.transcript[idx] = entry;
        } else if let Some(idx) = self.active_assistant_entry
            && idx <= self.transcript.len()
        {
            self.transcript.insert(idx, entry);
            self.active_plan_entry = Some(idx);
            self.active_assistant_entry = Some(idx + 1);
            for tool in &mut self.tools {
                if tool.entry >= idx {
                    tool.entry += 1;
                }
            }
        } else {
            let idx = self.transcript.len();
            self.transcript.push(entry);
            self.active_plan_entry = Some(idx);
        }
        self.scroll_from_bottom = 0;
    }
    pub fn push_notice(&mut self, text: impl Into<String>) {
        self.push_notice_entry(TranscriptEntry::new(TranscriptRole::Notice, text));
    }
    pub fn push_activity_notice(&mut self, text: impl Into<String>) {
        let mut entry = TranscriptEntry::new(TranscriptRole::Notice, text);
        entry.collapsible_activity = true;
        self.push_notice_entry(entry);
    }
    fn push_notice_entry(&mut self, entry: TranscriptEntry) {
        if let Some(idx) = self.active_assistant_entry
            && idx <= self.transcript.len()
        {
            self.transcript.insert(idx, entry);
            self.active_assistant_entry = Some(idx + 1);
            if let Some(plan_idx) = &mut self.active_plan_entry
                && *plan_idx >= idx
            {
                *plan_idx += 1;
            }
            for tool in &mut self.tools {
                if tool.entry >= idx {
                    tool.entry += 1;
                }
            }
        } else {
            self.transcript.push(entry);
        }
        self.scroll_from_bottom = 0;
    }
    pub fn push_plan(&mut self, text: impl Into<String>) {
        self.transcript
            .push(TranscriptEntry::new(TranscriptRole::Plan, text));
        self.scroll_from_bottom = 0;
    }
    #[cfg(test)]
    pub fn push_assistant(&mut self, text: impl Into<String>) {
        self.flush_assistant_reveal();
        self.transcript
            .push(TranscriptEntry::new(TranscriptRole::Assistant, text));
        self.scroll_from_bottom = 0;
    }
    fn upsert_active_assistant_entry(&mut self, text: String) {
        if let Some(idx) = self.active_assistant_entry
            && idx < self.transcript.len()
            && self.transcript[idx].role == TranscriptRole::Assistant
        {
            self.transcript[idx] = TranscriptEntry::new(TranscriptRole::Assistant, text);
        } else {
            let idx = self.transcript.len();
            self.transcript
                .push(TranscriptEntry::new(TranscriptRole::Assistant, text));
            self.active_assistant_entry = Some(idx);
        }
    }
    pub fn append_assistant_delta(&mut self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        let pacer = self
            .assistant_pacer
            .get_or_insert_with(crate::agent::ProgressiveMarkdownPacer::default);
        pacer.push_delta(delta);
        if self.active_assistant_entry.is_none() {
            self.tick_assistant_reveal();
        } else {
            self.tick_assistant_reveal_if_due(std::time::Duration::from_millis(18));
        }
    }
    pub fn begin_assistant_reveal(&mut self, summary: String, post_notices: Vec<String>) {
        let pacer = self
            .assistant_pacer
            .get_or_insert_with(crate::agent::ProgressiveMarkdownPacer::default);
        pacer.finish_with_authoritative(&summary);
        self.pending_post_assistant_notices = post_notices;
        self.tick_assistant_reveal();
    }
    pub fn tick_assistant_reveal(&mut self) -> bool {
        let Some(mut pacer) = self.assistant_pacer.take() else {
            return false;
        };
        let revealed = pacer.step();
        let done = pacer.is_done();
        let mut changed = false;
        if let Some(text) = revealed {
            self.upsert_active_assistant_entry(text);
            self.last_assistant_tick = Some(std::time::Instant::now());
            changed = true;
        }
        if done {
            self.active_assistant_entry = None;
            self.last_assistant_tick = None;
            let notices = std::mem::take(&mut self.pending_post_assistant_notices);
            for notice in notices {
                self.transcript
                    .push(TranscriptEntry::new(TranscriptRole::Notice, notice));
                changed = true;
            }
        } else {
            self.assistant_pacer = Some(pacer);
        }
        changed
    }
    pub(super) fn tick_assistant_reveal_if_due(
        &mut self,
        min_interval: std::time::Duration,
    ) -> bool {
        if self.assistant_pacer.is_none() {
            return false;
        }
        if self
            .last_assistant_tick
            .is_some_and(|last| last.elapsed() < min_interval)
        {
            return false;
        }
        self.tick_assistant_reveal()
    }
    pub fn flush_assistant_reveal(&mut self) {
        if let Some(mut pacer) = self.assistant_pacer.take()
            && let Some(text) = pacer.flush_all()
        {
            self.upsert_active_assistant_entry(text);
        }
        self.active_assistant_entry = None;
        self.last_assistant_tick = None;
        let notices = std::mem::take(&mut self.pending_post_assistant_notices);
        for notice in notices {
            self.transcript
                .push(TranscriptEntry::new(TranscriptRole::Notice, notice));
        }
    }
    pub fn has_pending_assistant_reveal(&self) -> bool {
        self.assistant_pacer.is_some()
    }
    pub(super) fn has_unfinished_assistant_stream(&self) -> bool {
        self.assistant_pacer
            .as_ref()
            .is_some_and(|pacer| !pacer.is_completed())
    }
    pub fn clear_transcript(&mut self) {
        self.transcript.clear();
        self.tools.clear();
        self.swarm_agents.clear();
        self.assistant_pacer = None;
        self.active_assistant_entry = None;
        self.active_plan_entry = None;
        self.pending_post_assistant_notices.clear();
        if self
            .dialog
            .as_ref()
            .is_some_and(|dialog| dialog.is_tool_details())
        {
            self.dialog = None;
        }
        self.thoughts.clear();
        self.thought_modal = None;
        self.tool_viewer = None;
        self.expanded_activity_groups.clear();
        self.hovered_activity_group = None;
        self.scroll_from_bottom = 0;
        self.selection_mode = false;
    }
    pub fn sync_session(&mut self, session: &InteractiveSession) {
        if self.current_dir != session.current_dir {
            self.stop_mods();
        }
        self.model = active_model(&session.config.ai_provider, &session.config).to_owned();
        self.thinking_status = format_thinking_status(&session.config);
        self.provider = format_provider_display_name(&session.config.ai_provider, &session.config);
        self.workspace = format_workspace_with_branch(&session.current_dir);
        self.current_dir = session.current_dir.clone();
        self.mode = TurnMode::of(session);
        self.history = session.history.clone();
    }
    pub(super) fn stop_mods(&mut self) {
        if !self.chat_id.is_empty() {
            let chat =
                mint_core::scoped_chat_id(&self.chat_id, Some(&self.current_dir.to_string_lossy()));
            mint_core::mods::close_chat(&self.current_dir, &chat);
        }
        self.mods.clear();
        self.mods_open = false;
    }
    pub(super) fn mod_input_value<'a>(&'a self, control: &'a crate::mods_ui::Control) -> &'a str {
        self.mod_input
            .as_ref()
            .filter(|(initial, _)| initial == &control.value)
            .map_or(&control.value, |(_, draft)| draft)
    }
    pub(super) fn mod_input_draft(&mut self, control: &crate::mods_ui::Control) -> &mut String {
        if self
            .mod_input
            .as_ref()
            .is_none_or(|(initial, _)| initial != &control.value)
        {
            self.mod_input = Some((control.value.clone(), control.value.clone()));
        }
        &mut self.mod_input.as_mut().unwrap().1
    }
    pub(super) fn history_previous(&mut self) {
        if self.history.is_empty() {
            return;
        }
        if self.history_index.is_none() {
            self.draft_before_history = self.composer_text().chars().collect();
        }
        let index = self
            .history_index
            .map(|index| index.saturating_sub(1))
            .unwrap_or(self.history.len() - 1);
        self.history_index = Some(index);
        self.set_draft(self.history[index].clone());
    }
    pub(super) fn history_next(&mut self) {
        let Some(index) = self.history_index else {
            return;
        };
        if index + 1 < self.history.len() {
            let next = index + 1;
            self.history_index = Some(next);
            self.set_draft(self.history[next].clone());
        } else {
            self.history_index = None;
            self.composer = std::mem::take(&mut self.draft_before_history);
        }
        self.cursor = self.composer.len();
    }
    pub(super) fn suggestions(&self) -> Vec<(String, String)> {
        let mut results = Vec::new();
        if !self.coop_mentions.is_empty() {
            let cursor = self.cursor.min(self.composer.len());
            let start = self.composer[..cursor]
                .iter()
                .rposition(|c| c.is_whitespace())
                .map_or(0, |index| index + 1);
            if self.composer.get(start) == Some(&'@') {
                let query: String = self.composer[start..cursor]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase();
                for (handle, desc) in &self.coop_mentions {
                    if handle.to_ascii_lowercase().starts_with(&query)
                        || desc
                            .to_ascii_lowercase()
                            .contains(query.trim_start_matches('@'))
                    {
                        results.push((handle.clone(), desc.clone()));
                    }
                }
            }
        }
        results.extend(match_composer_suggestions(
            &self.composer,
            self.cursor,
            &self.current_dir,
        ));
        results
    }
    pub(super) fn apply_selected_suggestion(&mut self) -> bool {
        let suggestions = self.suggestions();
        let Some((token, _)) = suggestions.get(self.slash_selected % suggestions.len().max(1))
        else {
            return false;
        };
        let cursor = self.cursor.min(self.composer.len());
        let start = if token.starts_with('@') {
            self.composer[..cursor]
                .iter()
                .rposition(|c| c.is_whitespace())
                .map_or(0, |index| index + 1)
        } else {
            0
        };
        let word_end = self.composer[cursor..]
            .iter()
            .position(|c| c.is_whitespace())
            .map_or(self.composer.len(), |offset| cursor + offset);
        let paste_start = self
            .collapsed_pastes
            .iter()
            .find(|paste| paste.range.start >= cursor)
            .map(|paste| paste.range.start);
        let end = paste_start.map_or(word_end, |start| word_end.min(start));
        let needs_space = end == self.composer.len() || paste_start == Some(end);
        let replacement = if needs_space {
            format!("{token} ")
        } else {
            token.clone()
        };
        self.replace_composer(start..end, &replacement);
        if !needs_space {
            self.cursor += 1;
        }
        self.slash_selected = 0;
        true
    }
    pub fn set_notice(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), std::time::Instant::now()));
    }
    /// Shift+Tab. A running turn keeps the mode it started with.
    pub(super) fn cycle_mode(&mut self, turn_running: bool) {
        // Co-op rooms have no Plan mode.
        let with_plan = self.active_coop_context.is_none();
        let notice = match self.mode.cycle(with_plan) {
            Ok(()) if turn_running => format!("{} · from your next message", self.mode.notice()),
            Ok(()) => self.mode.notice(),
            Err(error) => format!("Could not save the mode: {error}"),
        };
        self.set_notice(notice);
    }
    pub fn clear_notice(&mut self) {
        self.notice = None;
    }
    pub fn active_notice(&self) -> Option<&str> {
        self.notice.as_ref().and_then(|(text, created)| {
            if text.starts_with("Terminal too small")
                || self.editing_turn.is_some()
                || created.elapsed() < std::time::Duration::from_millis(2500)
            {
                Some(text.as_str())
            } else {
                None
            }
        })
    }

    pub(super) fn enter_edit_turn(&mut self) -> bool {
        let scoped =
            mint_core::scoped_chat_id(&self.chat_id, Some(&self.current_dir.to_string_lossy()));
        let Ok(memory) = mint_core::MemoryStore::open_default() else {
            self.set_notice("Failed to open conversation memory");
            return false;
        };
        let Ok(rows) = memory.interactions_for_chat(&scoped) else {
            self.set_notice("No previous turn found to edit or retry");
            return false;
        };
        if let Some(last) = rows.last() {
            let turn_num = rows.len();
            self.editing_turn = Some((last.id, turn_num));
            self.set_draft(clean_user_prompt(&last.user_text));
            self.cursor = self.composer.len();
            self.set_notice(format!(
                "[Mode: Edit Turn #{} — Resending will replace this turn and clear its previous response | Esc to cancel]",
                turn_num
            ));
            true
        } else {
            self.set_notice("No previous turn found to edit or retry");
            false
        }
    }

    pub(super) fn cancel_edit_turn(&mut self) {
        self.editing_turn = None;
        self.take_prompt();
        self.clear_notice();
    }
    pub(super) fn notice_visibility_changed_since_draw(&self, painted_visible: bool) -> bool {
        painted_visible != self.active_notice().is_some()
    }

    pub(super) fn toggle_activity_group(&mut self, group_key: usize) {
        if !self.expanded_activity_groups.remove(&group_key) {
            self.expanded_activity_groups.insert(group_key);
        }
    }

    fn entry_first_plain_line(entry: &TranscriptEntry) -> &str {
        entry
            .plain_lines
            .first()
            .map(String::as_str)
            .unwrap_or(entry.text.as_str())
    }

    fn is_run_summary_notice(plain: &str) -> bool {
        let trimmed = plain.trim_start();
        trimmed.starts_with("✓ Verified in ")
            || trimmed.starts_with("✓ Completed in ")
            || trimmed.starts_with("✓ Done in ")
            || trimmed.starts_with("? Unverified in ")
            || trimmed.starts_with("⚠ Unverified in ")
            || trimmed.starts_with("⚠ Completed with ")
            || trimmed.starts_with("○ Blocked in ")
            || trimmed.starts_with("↺ Rolled back in ")
            || trimmed.starts_with("✗ Failed in ")
    }

    fn is_collapsible_activity_entry(&self, entry_index: usize) -> bool {
        let Some(entry) = self.transcript.get(entry_index) else {
            return false;
        };
        if entry.role != TranscriptRole::Notice {
            return false;
        }
        if entry.collapsible_activity {
            return true;
        }
        let plain = Self::entry_first_plain_line(entry);
        let trimmed = plain.trim_start();
        trimmed.starts_with("Thought · ")
            || Self::is_run_summary_notice(plain)
            || trimmed.contains("Switched provider:")
            || trimmed.starts_with("Retrying ")
            || trimmed.starts_with("Auto-compact")
            || trimmed.starts_with("Context compacted")
            || self.tools.iter().any(|tool| tool.entry == entry_index)
    }

    fn build_activity_summary_label(&self, entry_indices: &[usize]) -> String {
        let mut duration: Option<String> = None;
        let mut thought_duration: Option<String> = None;
        let mut tool_count = 0usize;
        let mut warning_count = 0usize;
        let mut plan_progress: Option<(usize, usize)> = None;
        let mut status_badge: Option<&'static str> = None;

        for &idx in entry_indices {
            if self.tools.iter().any(|tool| tool.entry == idx) {
                tool_count += 1;
                continue;
            }
            if let Some(progress) = self.transcript[idx].plan_progress {
                plan_progress = Some(progress);
                continue;
            }
            let text = Self::entry_first_plain_line(&self.transcript[idx]).trim();
            if text.starts_with("[Warning] ") {
                warning_count += 1;
            } else if let Some(rest) = text.strip_prefix("Thought · ") {
                let elapsed = rest.split(" (").next().unwrap_or(rest).trim();
                if !elapsed.is_empty() && elapsed != "time unavailable" {
                    thought_duration = Some(elapsed.to_owned());
                } else if thought_duration.is_none() {
                    thought_duration = Some(String::new());
                }
            } else if Self::is_run_summary_notice(text) {
                if text.starts_with("✓ Verified in ") {
                    status_badge = Some("✓ Verified");
                } else if text.starts_with("✓ Completed in ") || text.starts_with("✓ Done in ")
                {
                    status_badge = Some("✓ Completed");
                } else if text.starts_with("? Unverified") || text.starts_with("⚠ Unverified") {
                    status_badge = Some("? Unverified");
                } else if text.starts_with("⚠ Completed with ") {
                    status_badge = Some("⚠ Completed");
                } else if text.starts_with("○ Blocked") {
                    status_badge = Some("○ Blocked");
                } else if text.starts_with("↺ Rolled back") {
                    status_badge = Some("↺ Rolled back");
                } else if text.starts_with("✗ ") {
                    status_badge = Some("✗ Failed");
                }
                if let Some(after_in) = text.split(" in ").nth(1) {
                    let dur = after_in.split(['•', '·', ' ']).next().unwrap_or("").trim();
                    if !dur.is_empty() {
                        duration = Some(dur.to_owned());
                    }
                }
            }
        }

        let mut parts = Vec::new();
        if let Some(dur) = duration {
            parts.push(format!("Worked for {dur}"));
        } else if let Some(ref td) = thought_duration {
            if td.is_empty() {
                parts.push("Thought".to_owned());
            } else {
                parts.push(format!("Thought for {td}"));
            }
        }
        if thought_duration.is_some() && parts.first().is_some_and(|p| p.starts_with("Worked")) {
            if let Some(td) = thought_duration.filter(|s| !s.is_empty()) {
                parts.push(format!("Thought {td}"));
            } else {
                parts.push("Thought".to_owned());
            }
        }
        if tool_count > 0 {
            let noun = if tool_count == 1 { "tool" } else { "tools" };
            parts.push(format!("{tool_count} {noun}"));
        }
        if let Some((completed, total)) = plan_progress {
            parts.push(format!("📋 {completed}/{total}"));
        }
        if let Some(badge) = status_badge {
            parts.push(badge.to_owned());
        }
        if warning_count > 0 {
            let noun = if warning_count == 1 {
                "warning"
            } else {
                "warnings"
            };
            parts.push(format!("⚠ {warning_count} {noun}"));
        }
        if parts.is_empty() {
            "Turn activity".to_owned()
        } else {
            parts.join(" · ")
        }
    }

    pub(super) fn compute_turn_activity_groups(&self) -> Vec<TurnActivityGroup> {
        let mut groups = Vec::new();
        let live_thought_active = self.live_thought().is_some();
        let mut i = 0usize;
        while i < self.transcript.len() {
            // A plan with open tasks belongs to the turn but stays visible, so it
            // must not cut off the activity on its other side.
            let in_turn = |index: usize| {
                self.is_collapsible_activity_entry(index)
                    || self
                        .transcript
                        .get(index)
                        .is_some_and(|entry| entry.plan_progress.is_some())
            };
            if !in_turn(i) {
                i += 1;
                continue;
            }
            let start = i;
            let mut indices = Vec::new();
            while in_turn(i) {
                if self.is_collapsible_activity_entry(i) {
                    indices.push(i);
                }
                i += 1;
            }
            // Only collapse once the turn has a completed Assistant reply right after it
            // and no tool/thought in this group is still running.
            let followed_by_completed_assistant = i < self.transcript.len()
                && self.transcript[i].role == TranscriptRole::Assistant
                && self.active_assistant_entry != Some(i)
                && !live_thought_active
                && !indices.iter().any(|&entry_idx| {
                    self.tools
                        .iter()
                        .any(|tool| tool.entry == entry_idx && tool.running())
                });
            if followed_by_completed_assistant && !indices.is_empty() {
                let summary_label = self.build_activity_summary_label(&indices);
                groups.push(TurnActivityGroup {
                    key: start,
                    entry_indices: indices,
                    summary_label,
                });
            }
        }
        groups
    }

    fn parse_thought_inline_spans(line: &str, base: Style, bold: Style) -> Vec<Span<'static>> {
        let mut spans = Vec::new();
        let mut rest = line;
        while let Some(start) = rest.find("**") {
            let before = &rest[..start];
            if !before.is_empty() {
                spans.push(Span::styled(before.to_owned(), base));
            }
            let after_open = &rest[start + 2..];
            if let Some(end) = after_open.find("**") {
                let inner = &after_open[..end];
                if !inner.is_empty() {
                    spans.push(Span::styled(inner.to_owned(), bold));
                }
                rest = &after_open[end + 2..];
            } else {
                spans.push(Span::styled(rest[start..].to_owned(), base));
                rest = "";
                break;
            }
        }
        if !rest.is_empty() {
            spans.push(Span::styled(rest.to_owned(), base));
        }
        spans
    }

    fn render_thought_excerpt_lines(
        text: &str,
        width: u16,
        max_lines: usize,
    ) -> Vec<Line<'static>> {
        let rail = Span::styled("  │ ", Style::default().fg(crate::terminal_theme::SUBTLE));
        let body_style = Style::default().fg(crate::terminal_theme::MUTED);
        let bold_style = Style::default()
            .fg(crate::terminal_theme::MUTED)
            .add_modifier(Modifier::BOLD);
        let inner_width = (width as usize).saturating_sub(5).max(16);

        let mut all_lines: Vec<Line<'static>> = Vec::new();
        for raw in text
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
        {
            let trimmed = raw.trim();
            if let Some(heading) = trimmed
                .strip_prefix("**")
                .and_then(|s| s.strip_suffix("**"))
                .filter(|s| !s.is_empty() && !s.contains("**"))
            {
                for wrapped in textwrap::wrap(heading, inner_width) {
                    all_lines.push(Line::from(vec![
                        rail.clone(),
                        Span::styled(wrapped.into_owned(), bold_style),
                    ]));
                }
            } else {
                for wrapped in textwrap::wrap(trimmed, inner_width) {
                    let mut spans = vec![rail.clone()];
                    spans.extend(Self::parse_thought_inline_spans(
                        wrapped.as_ref(),
                        body_style,
                        bold_style,
                    ));
                    all_lines.push(Line::from(spans));
                }
            }
        }

        if all_lines.len() > max_lines {
            let hidden = all_lines.len() - max_lines;
            all_lines.truncate(max_lines);
            all_lines.push(Line::from(vec![
                rail,
                Span::styled(
                    format!("… +{hidden} more lines (Ctrl+T to view full thought)"),
                    Style::default().fg(crate::terminal_theme::SUBTLE),
                ),
            ]));
        }
        all_lines
    }

    pub(crate) fn insert_coop_mention(&mut self, handle: &str) {
        let clean = handle.trim().trim_start_matches('@');
        if clean.is_empty() {
            return;
        }
        let needs_leading_space = !self.composer.is_empty()
            && self
                .composer
                .get(self.cursor.saturating_sub(1))
                .is_some_and(|c| !c.is_whitespace());
        let insert_text = if needs_leading_space {
            format!(" @{clean} ")
        } else {
            format!("@{clean} ")
        };
        let insert_chars: Vec<char> = insert_text.chars().collect();
        let pos = self.cursor.min(self.composer.len());
        self.composer.splice(pos..pos, insert_chars.iter().copied());
        self.cursor = pos + insert_chars.len();
    }

    pub(super) fn banner_lines(&self, width: u16) -> Vec<Line<'static>> {
        if self.active_coop_context.is_some() {
            return Vec::new();
        }
        let line1_text = format!(
            "[Mint] v{} | Active AI: {}",
            env!("CARGO_PKG_VERSION"),
            self.provider
        );
        let now = chrono::Local::now();
        let buddhist_year = now.format("%Y").to_string().parse::<i32>().unwrap_or(2026) + 543;
        let line2_text = format!(
            "{}/{:02}/{} {:02}:{:02} • {}",
            now.format("%d"),
            now.format("%m"),
            buddhist_year,
            now.format("%H"),
            now.format("%M"),
            self.model
        );
        let content_width = line1_text.chars().count().max(line2_text.chars().count());
        let box_width = content_width + 4;
        let logo_rows = [
            " __  __ _       _    ___ _    ___",
            r"|  \/  (_)_ __ | |_ / __| |  |_ _|",
            r"| |\/| | | '_ \|  _| (__| |__ | |",
            r"|_|  |_|_|_| |_|\___|\___|\___|___|",
        ];
        let border_style = Style::default().fg(crate::terminal_theme::MUTED);
        let accent_style = Style::default()
            .fg(crate::terminal_theme::ACCENT)
            .add_modifier(Modifier::BOLD);

        if (width as usize) >= 37 + box_width {
            let horiz = "─".repeat(content_width + 2);
            let pad1 = content_width.saturating_sub(line1_text.chars().count());
            let pad2 = content_width.saturating_sub(line2_text.chars().count());
            let logo_pad = |row: &str| " ".repeat(37usize.saturating_sub(row.chars().count()));
            vec![
                Line::from(vec![
                    Span::styled(logo_rows[0], accent_style),
                    Span::raw(logo_pad(logo_rows[0])),
                    Span::styled(format!("╭{horiz}╮"), border_style),
                ]),
                Line::from(vec![
                    Span::styled(logo_rows[1], accent_style),
                    Span::raw(logo_pad(logo_rows[1])),
                    Span::styled("│ ", border_style),
                    Span::styled("[Mint] ", accent_style),
                    Span::styled(
                        format!(
                            "v{} | Active AI: {}",
                            env!("CARGO_PKG_VERSION"),
                            self.provider
                        ),
                        Style::default()
                            .fg(crate::terminal_theme::TEXT)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(" ".repeat(pad1)),
                    Span::styled(" │", border_style),
                ]),
                Line::from(vec![
                    Span::styled(logo_rows[2], accent_style),
                    Span::raw(logo_pad(logo_rows[2])),
                    Span::styled("│ ", border_style),
                    Span::styled(line2_text, border_style),
                    Span::raw(" ".repeat(pad2)),
                    Span::styled(" │", border_style),
                ]),
                Line::from(vec![
                    Span::styled(logo_rows[3], accent_style),
                    Span::raw(logo_pad(logo_rows[3])),
                    Span::styled(format!("╰{horiz}╯"), border_style),
                ]),
                Line::default(),
            ]
        } else {
            vec![
                Line::from(vec![
                    Span::styled("[Mint] ", accent_style),
                    Span::styled(
                        format!(
                            "v{} | Active AI: {}",
                            env!("CARGO_PKG_VERSION"),
                            self.provider
                        ),
                        Style::default()
                            .fg(crate::terminal_theme::TEXT)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(Span::styled(line2_text, border_style)),
                Line::default(),
            ]
        }
    }

    #[cfg(test)]
    pub(super) fn transcript_text(&self, width: u16) -> Text<'static> {
        self.build_transcript_text_with_anchors(width, false).0
    }

    pub(super) fn render_transcript_text_with_anchors(
        &self,
        width: u16,
    ) -> (
        Text<'static>,
        Vec<UserPromptAnchor>,
        Vec<ActivityToggleAnchor>,
    ) {
        self.build_transcript_text_with_anchors(width, true)
    }

    fn build_transcript_text_with_anchors(
        &self,
        width: u16,
        include_banner: bool,
    ) -> (
        Text<'static>,
        Vec<UserPromptAnchor>,
        Vec<ActivityToggleAnchor>,
    ) {
        let mut lines = Vec::new();
        let mut user_anchors = Vec::new();
        let mut activity_anchors = Vec::new();
        if include_banner {
            lines.extend(self.banner_lines(width));
        }

        let groups = self.compute_turn_activity_groups();
        let mut group_by_start: std::collections::HashMap<usize, usize> =
            std::collections::HashMap::new();
        let mut grouped_entries: std::collections::HashSet<usize> =
            std::collections::HashSet::new();
        for (group_idx, group) in groups.iter().enumerate() {
            group_by_start.insert(group.key, group_idx);
            for &entry_idx in &group.entry_indices {
                grouped_entries.insert(entry_idx);
            }
        }

        // Map each "Thought · ..." entry in transcript order to its corresponding
        // ThinkingSegment so expanded inline groups can display the thought excerpt.
        let mut thought_entry_to_segment: std::collections::HashMap<usize, usize> =
            std::collections::HashMap::new();
        let mut thought_cursor = 0usize;
        for (idx, entry) in self.transcript.iter().enumerate() {
            if entry.role == TranscriptRole::Notice
                && entry.text.starts_with("Thought · ")
                && thought_cursor < self.thoughts.len()
            {
                thought_entry_to_segment.insert(idx, thought_cursor);
                thought_cursor += 1;
            }
        }

        let selected_start = self.selection_anchor.min(self.selection_head);
        let selected_end = self.selection_anchor.max(self.selection_head);
        let mut line_index = 0usize;
        let tokens = crate::terminal_theme::theme_tokens(self.theme);

        for (entry_index, entry) in self.transcript.iter().enumerate() {
            if let Some(&group_idx) = group_by_start.get(&entry_index) {
                let group = &groups[group_idx];
                let expanded = self.expanded_activity_groups.contains(&group.key);
                let hovered = self.hovered_activity_group == Some(group.key);
                let header_line_idx = lines.len();
                let (caret, style) = if expanded {
                    (
                        "▾ ",
                        Style::default()
                            .fg(crate::terminal_theme::BLUE)
                            .add_modifier(Modifier::BOLD),
                    )
                } else if hovered {
                    (
                        "▸ ",
                        Style::default()
                            .fg(crate::terminal_theme::BLUE)
                            .add_modifier(Modifier::BOLD),
                    )
                } else {
                    ("▸ ", Style::default().fg(crate::terminal_theme::MUTED))
                };
                lines.push(Line::from(vec![
                    Span::styled(caret, style),
                    Span::styled(group.summary_label.clone(), style),
                ]));
                activity_anchors.push(ActivityToggleAnchor {
                    line: header_line_idx,
                    group_key: group.key,
                });
                if expanded {
                    for (member_pos, &member_idx) in group.entry_indices.iter().enumerate() {
                        if member_pos > 0 {
                            lines.push(Line::default());
                        }
                        if let Some(tool) = self.tools.iter().find(|t| t.entry == member_idx) {
                            for tool_line in tool.lines_with_theme(width.saturating_sub(2), tokens)
                            {
                                let mut spans = vec![Span::raw("  ")];
                                spans.extend(tool_line.spans);
                                lines.push(Line::from(spans));
                            }
                            continue;
                        }
                        if let Some(&seg_idx) = thought_entry_to_segment.get(&member_idx)
                            && let Some(segment) = self.thoughts.get(seg_idx)
                        {
                            lines.extend(Self::render_thought_excerpt_lines(
                                &segment.text,
                                width,
                                12,
                            ));
                            continue;
                        }
                        let member = &self.transcript[member_idx];
                        for member_line in member.lines_for_width(width.saturating_sub(2)).iter() {
                            let mut spans = vec![Span::raw("  ")];
                            spans.extend(member_line.spans.clone());
                            lines.push(Line::from(spans));
                        }
                    }
                    lines.push(Line::default());
                }
            }
            if grouped_entries.contains(&entry_index) {
                continue;
            }

            let role_header = match entry.role {
                TranscriptRole::User => None,
                TranscriptRole::Assistant => None,
                TranscriptRole::Notice => None,
                TranscriptRole::Command => Some(("Command", crate::terminal_theme::ACCENT)),
                TranscriptRole::ReleaseNotes | TranscriptRole::Plan => None,
                TranscriptRole::System => Some(("System", crate::terminal_theme::WARNING)),
            };
            if let Some((label, color)) = role_header {
                let selected =
                    self.selection_mode && (selected_start..=selected_end).contains(&line_index);
                let header = Line::from(Span::styled(
                    format!("{label} ›"),
                    Style::default()
                        .fg(color)
                        .add_modifier(Modifier::BOLD)
                        .add_modifier(if selected {
                            Modifier::REVERSED
                        } else {
                            Modifier::empty()
                        }),
                ));
                lines.push(header);
                line_index += 1;
            }
            let tool_lines = self
                .tools
                .iter()
                .find(|tool| tool.entry == entry_index)
                .map(|tool| tool.lines_with_theme(width, tokens));
            let reflowed_entry_lines = entry.lines_for_width(width);
            let empty_user_line = [Line::default()];
            let content_lines = if let Some(lines) = tool_lines.as_ref() {
                lines.as_slice()
            } else if entry.role == TranscriptRole::User && reflowed_entry_lines.is_empty() {
                &empty_user_line[..]
            } else {
                reflowed_entry_lines.as_ref()
            };
            if entry.role == TranscriptRole::Assistant
                && let Some((ref badge, color)) = entry.speaker_header
            {
                let selected =
                    self.selection_mode && (selected_start..=selected_end).contains(&line_index);
                let style = Style::default()
                    .fg(color)
                    .add_modifier(Modifier::BOLD)
                    .add_modifier(if selected {
                        Modifier::REVERSED
                    } else {
                        Modifier::empty()
                    });
                lines.push(Line::from(vec![
                    Span::styled("● ", style),
                    Span::styled(badge.clone(), style),
                ]));
                line_index += 1;
            }
            let user_start_line = (entry.role == TranscriptRole::User).then_some(lines.len());
            for (content_index, content_line) in content_lines.iter().enumerate() {
                let selected =
                    self.selection_mode && (selected_start..=selected_end).contains(&line_index);
                let mut sel_line = content_line.clone();
                if entry.role == TranscriptRole::User && content_index == 0 {
                    sel_line.spans.insert(
                        0,
                        Span::styled("› ", Style::default().fg(crate::terminal_theme::MUTED)),
                    );
                }
                if entry.role == TranscriptRole::Assistant
                    && content_index == 0
                    && entry.speaker_header.is_none()
                {
                    sel_line.spans.insert(
                        0,
                        Span::styled(
                            "● ",
                            Style::default()
                                .fg(crate::terminal_theme::ACCENT)
                                .add_modifier(Modifier::BOLD),
                        ),
                    );
                }
                if entry.role == TranscriptRole::Notice {
                    for span in &mut sel_line.spans {
                        if span.style.fg.is_none() {
                            span.style = span.style.fg(crate::terminal_theme::TEXT);
                        }
                    }
                }
                // Short AI text replies have no explicit ANSI color — default
                // them to plain white so they don't appear in the terminal's
                // dim default foreground.
                if entry.role == TranscriptRole::Assistant {
                    for span in &mut sel_line.spans {
                        if span.style.fg.is_none() {
                            span.style = span.style.fg(crate::terminal_theme::TEXT);
                        }
                    }
                }
                if selected {
                    for span in &mut sel_line.spans {
                        span.style = span.style.add_modifier(Modifier::REVERSED);
                    }
                }
                if entry.role == TranscriptRole::User {
                    lines.extend(highlighted_user_content(sel_line, width));
                } else {
                    lines.push(sel_line);
                }
                line_index += 1;
            }
            if let Some(start_line) = user_start_line {
                let end_line = lines.len();
                let preview = entry
                    .plain_lines
                    .join(" ")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                user_anchors.push(UserPromptAnchor {
                    start_line,
                    end_line,
                    preview,
                });
            }
            let selected =
                self.selection_mode && (selected_start..=selected_end).contains(&line_index);
            let mut style = Style::default();
            if selected {
                style = style.add_modifier(Modifier::REVERSED);
            }
            lines.push(Line::styled("", style));
            line_index += 1;
        }
        (Text::from(lines), user_anchors, activity_anchors)
    }
    pub(super) fn plain_transcript_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for entry in &self.transcript {
            if entry.role == TranscriptRole::User {
                let mut content = entry.plain_lines.iter();
                lines.push(format!("› {}", content.next().map_or("", String::as_str)));
                lines.extend(content.cloned());
                lines.push(String::new());
                continue;
            }
            if let Some(header) = match entry.role {
                TranscriptRole::User => None,
                TranscriptRole::Assistant => None,
                TranscriptRole::Notice => None,
                TranscriptRole::Command => Some("Command ›"),
                TranscriptRole::ReleaseNotes | TranscriptRole::Plan => None,
                TranscriptRole::System => Some("System ›"),
            } {
                lines.push(header.to_owned());
            }
            if entry.role == TranscriptRole::Assistant
                && let Some((ref badge, _)) = entry.speaker_header
            {
                lines.push(format!("● {badge}"));
            }
            lines.extend(entry.plain_lines.iter().cloned());
            lines.push(String::new());
        }
        lines
    }
    pub(super) fn selected_text(&self) -> String {
        let lines = self.plain_transcript_lines();
        if lines.is_empty() {
            return String::new();
        }
        let start = self
            .selection_anchor
            .min(self.selection_head)
            .min(lines.len() - 1);
        let end = self
            .selection_anchor
            .max(self.selection_head)
            .min(lines.len() - 1);
        lines[start..=end].join("\n")
    }
    pub(super) fn mod_viewport(&self, area: Rect) -> mint_core::mods::Viewport {
        let (body, _) = mod_layout(
            area,
            self.mods_open && self.dialog.is_none() && self.thought_modal.is_none(),
        );
        mint_core::mods::Viewport {
            surface: Some("terminal".into()),
            columns: (body.width > 0).then_some(body.width),
            rows: (body.height > 0).then_some(body.height),
            side_panel_open: self.mods_open,
            ..Default::default()
        }
    }
}

pub(crate) fn format_user_transcript_text(raw: &str) -> String {
    if let Some(doc_idx) = raw.find("Attached document:") {
        let prefix = raw[..doc_idx].trim();
        let rest = &raw[doc_idx..];
        let filename = rest
            .strip_prefix("Attached document:")
            .and_then(|s| s.lines().next())
            .map(|s| s.trim())
            .unwrap_or("document");

        let line_count = if let Some(start_extract) = rest.find("--- Extracted document text ---\n")
        {
            let content_start = start_extract + "--- Extracted document text ---\n".len();
            if let Some(end_extract) =
                rest[content_start..].find("\n--- End extracted document text ---")
            {
                rest[content_start..content_start + end_extract]
                    .lines()
                    .count()
            } else {
                0
            }
        } else {
            0
        };

        if prefix.is_empty() {
            format!("[Attached document: {filename} ({line_count} lines)]")
        } else {
            format!("{prefix}\n\n[Attached document: {filename} ({line_count} lines)]")
        }
    } else {
        raw.to_string()
    }
}

pub(crate) fn clean_user_prompt(raw: &str) -> String {
    if let Some(doc_idx) = raw.find("Attached document:") {
        raw[..doc_idx].trim().to_string()
    } else {
        raw.to_string()
    }
}

fn elapsed_text(secs: u64) -> String {
    crate::agent::format_elapsed(std::time::Duration::from_secs(secs))
}
