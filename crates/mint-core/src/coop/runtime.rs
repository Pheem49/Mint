//! Multi-agent orchestration runtime for Co-op channels and 1-on-1 DMs.
//!
//! Supports:
//! - Direct 1-on-1 DM execution
//! - `@handle` targeted mention override and `@all` full-team broadcast
//! - Lead-led delegation (Team Lead replies + emits structured teammate assignments)
//! - Auto-routed Broadcast mode (lightweight single-turn router picks relevant teammates)
//! - Parallel read-only execution + per-workspace serialized write lane

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Instant;

use futures_util::stream::{self, StreamExt};
use serde::Deserialize;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::chat::send_chat_with_fallback;
use crate::orchestration::run_control;
use crate::orchestration::types::{
    AgentApproval, AgentProgress, ApprovalOutcome, compact_agent_progress,
};
use crate::orchestration::{orchestrate_agent_loop, scope_system_prompt_override};
use crate::swarm::{AgentPermissions, scope_permissions};
use crate::{ChatRequest, MintConfig};

use super::store::CoopStore;
use super::types::{
    CoopAgent, CoopDelegationTask, CoopEvent, CoopMessage, CoopRoom, CoopRoomKind, CoopRoutingMode,
    CoopRunStatus, CoopSenderKind, CoopTurnRequest,
};

static WORKSPACE_WRITE_LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Semaphore>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn workspace_write_semaphore(root: &Path) -> Arc<Semaphore> {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut guard = WORKSPACE_WRITE_LOCKS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard
        .entry(canonical)
        .or_insert_with(|| Arc::new(Semaphore::new(1)))
        .clone()
}

pub fn coop_room_chat_id(room_id: &str) -> String {
    format!("coop::{room_id}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentionTarget {
    All,
    Handles(Vec<String>),
    None,
}

/// Parses `@handle` / `@all` mentions from a user prompt, returning matched
/// room-member handles (deduplicated, preserving order).
pub fn parse_mentions(prompt: &str, members: &[CoopAgent]) -> MentionTarget {
    let valid_handles: HashSet<String> = members
        .iter()
        .map(|a| a.handle.to_ascii_lowercase())
        .collect();
    let mut matched = Vec::new();
    let mut saw_all = false;

    for token in prompt.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\'' | '!' | '?'
            )
    }) {
        let Some(raw) = token.strip_prefix('@') else {
            continue;
        };
        let cleaned = raw
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .to_ascii_lowercase();
        if cleaned.is_empty() {
            continue;
        }
        if cleaned == "all" || cleaned == "everyone" || cleaned == "team" {
            saw_all = true;
            continue;
        }
        if valid_handles.contains(&cleaned) && !matched.iter().any(|h| h == &cleaned) {
            matched.push(cleaned);
        }
    }

    if saw_all {
        MentionTarget::All
    } else if !matched.is_empty() {
        MentionTarget::Handles(matched)
    } else {
        MentionTarget::None
    }
}

/// Stateful streaming filter that suppresses `<coop_delegate>...</coop_delegate>`
/// blocks (even when the opening tag is split across arbitrary token chunks).
#[derive(Debug, Default)]
pub struct DelegateStreamFilter {
    pending: String,
    suppressing: bool,
}

impl DelegateStreamFilter {
    const OPEN_TAG: &'static str = "<coop_delegate>";

    pub fn push(&mut self, delta: &str) -> String {
        if self.suppressing || delta.is_empty() {
            return String::new();
        }
        self.pending.push_str(delta);
        if let Some(pos) = self.pending.find(Self::OPEN_TAG) {
            let visible = self.pending[..pos].to_string();
            self.pending.clear();
            self.suppressing = true;
            return visible;
        }
        // Hold back only a trailing prefix that could still complete `<coop_delegate>`.
        let max_keep = Self::OPEN_TAG.len() - 1;
        let mut hold_len = 0;
        let bytes = self.pending.as_bytes();
        let tag_bytes = Self::OPEN_TAG.as_bytes();
        let check_max = bytes.len().min(max_keep);
        for candidate in (1..=check_max).rev() {
            if bytes[bytes.len() - candidate..] == tag_bytes[..candidate] {
                hold_len = candidate;
                break;
            }
        }
        let emit_len = self.pending.len() - hold_len;
        if emit_len == 0 {
            return String::new();
        }
        let visible = self.pending[..emit_len].to_string();
        self.pending.drain(..emit_len);
        visible
    }

    pub fn finish(&mut self) -> String {
        if self.suppressing {
            self.pending.clear();
            return String::new();
        }
        std::mem::take(&mut self.pending)
    }
}

fn resolve_lead_agent<'a>(room: &CoopRoom, members: &'a [CoopAgent]) -> &'a CoopAgent {
    room.lead_agent_id
        .as_deref()
        .and_then(|id| members.iter().find(|m| m.id == id))
        .unwrap_or(&members[0])
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct PlannedAssignment {
    pub agent: String,
    pub task: String,
}

/// Extracts `<coop_delegate>[...]</coop_delegate>` assignments emitted by a Lead
/// Agent and returns `(clean_visible_reply, parsed_assignments)`.
pub fn extract_lead_delegations(raw: &str) -> (String, Vec<PlannedAssignment>) {
    let start_tag = "<coop_delegate>";
    let end_tag = "</coop_delegate>";
    let Some(start) = raw.find(start_tag) else {
        return (raw.trim().to_string(), Vec::new());
    };
    let rest = &raw[start + start_tag.len()..];
    let Some(end_rel) = rest.find(end_tag) else {
        return (raw.trim().to_string(), Vec::new());
    };

    let json_slice = rest[..end_rel].trim();
    let parsed = parse_assignments_json(json_slice);

    let before = raw[..start].trim_end();
    let after = rest[end_rel + end_tag.len()..].trim_start();
    let visible = match (before.is_empty(), after.is_empty()) {
        (true, true) => String::new(),
        (false, true) => before.to_string(),
        (true, false) => after.to_string(),
        (false, false) => format!("{before}\n\n{after}"),
    };
    (visible, parsed)
}

/// Parses a JSON array (or `{"assignments": [...]}` / fenced ```json``` block)
/// produced by the Lead Agent or Broadcast Router.
pub fn parse_assignments_json(raw: &str) -> Vec<PlannedAssignment> {
    let stripped = strip_json_fence(raw);
    if let Ok(items) = serde_json::from_str::<Vec<PlannedAssignment>>(stripped) {
        return sanitize_assignments(items);
    }
    if let Ok(obj) = serde_json::from_str::<serde_json::Value>(stripped) {
        for key in ["assignments", "tasks", "delegations", "agents"] {
            if let Some(arr) = obj.get(key)
                && let Ok(items) = serde_json::from_value::<Vec<PlannedAssignment>>(arr.clone())
            {
                return sanitize_assignments(items);
            }
        }
    }
    if let (Some(a), Some(b)) = (stripped.find('['), stripped.rfind(']'))
        && a < b
        && let Ok(items) = serde_json::from_str::<Vec<PlannedAssignment>>(&stripped[a..=b])
    {
        return sanitize_assignments(items);
    }
    Vec::new()
}

fn strip_json_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let after_lang = rest.split_once('\n').map(|(_, tail)| tail).unwrap_or(rest);
        return after_lang.trim().trim_end_matches("```").trim();
    }
    trimmed
}

fn sanitize_assignments(items: Vec<PlannedAssignment>) -> Vec<PlannedAssignment> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in items {
        let handle = item
            .agent
            .trim()
            .trim_start_matches('@')
            .to_ascii_lowercase();
        let task = item.task.trim().to_string();
        if !handle.is_empty() && !task.is_empty() && seen.insert(handle.clone()) {
            out.push(PlannedAssignment {
                agent: handle,
                task,
            });
        }
    }
    out
}

/// Executes a full Co-op turn for `request.room_id` (DM, `@mention`, `Lead`, or
/// `Broadcast`), streaming typed [`CoopEvent`]s and persisting all messages and
/// delegations to SQLite.
pub async fn run_coop_turn<Approve, Emit>(
    config: &MintConfig,
    store: &CoopStore,
    request: CoopTurnRequest,
    approve: Arc<Approve>,
    emit: Arc<Emit>,
) -> Result<String, String>
where
    Approve: Fn(&CoopAgent, &str, &AgentApproval) -> Result<ApprovalOutcome, String>
        + Send
        + Sync
        + 'static,
    Emit: Fn(CoopEvent) + Send + Sync + 'static,
{
    let prompt = request.prompt.trim().to_string();
    if prompt.is_empty() {
        return Err("Prompt cannot be empty".into());
    }

    let room = store
        .get_room(&request.room_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("Co-op room '{}' not found", request.room_id))?;

    let all_agents = store.list_agents().map_err(|e| e.to_string())?;
    let agent_map: HashMap<String, CoopAgent> =
        all_agents.into_iter().map(|a| (a.id.clone(), a)).collect();

    let members: Vec<CoopAgent> = room
        .member_agent_ids
        .iter()
        .filter_map(|id| agent_map.get(id).cloned())
        .collect();
    if members.is_empty() {
        return Err("This Co-op room has no agents assigned yet.".into());
    }

    let workspace_root = resolve_workspace_root(&room, request.workspace_path.as_deref());
    let active_session = match request
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(sid) => match store.get_session(sid).map_err(|e| e.to_string())? {
            Some(found) if found.room_id == room.id => found,
            _ => store
                .ensure_default_session(&room.id)
                .map_err(|e| e.to_string())?,
        },
        None => store
            .ensure_default_session(&room.id)
            .map_err(|e| e.to_string())?,
    };
    let session_id = active_session.id.clone();

    let history = store
        .list_messages_for_session(&room.id, Some(&session_id), 24)
        .unwrap_or_default();

    let run_id = format!("run-{}", Uuid::new_v4().simple());
    let mention_target = if room.kind == CoopRoomKind::Dm {
        MentionTarget::None
    } else {
        parse_mentions(&prompt, &members)
    };

    let mode_label = if room.kind == CoopRoomKind::Dm {
        "dm"
    } else {
        match &mention_target {
            MentionTarget::Handles(_) => "mention",
            MentionTarget::All => "broadcast_all",
            MentionTarget::None => room.routing_mode.as_str(),
        }
    };

    let user_msg = store
        .insert_user_message_in_session(&room.id, &session_id, &run_id, &prompt)
        .map_err(|e| e.to_string())?;
    let _ = store.create_run_in_session(
        &run_id,
        &room.id,
        Some(&session_id),
        user_msg.id,
        mode_label,
    );
    let session_title = store
        .get_session(&session_id)
        .ok()
        .flatten()
        .map(|s| s.title)
        .unwrap_or(active_session.title);

    emit(CoopEvent::RunStarted {
        run_id: run_id.clone(),
        room_id: room.id.clone(),
        session_id: session_id.clone(),
        session_title,
        mode: mode_label.to_string(),
        user_message: user_msg.clone(),
    });

    let run_chat_id = coop_room_chat_id(&room.id);
    let (outcome, was_cancelled) = run_control::scope(&run_chat_id, async {
        let res = match (room.kind, &mention_target, room.routing_mode) {
            (CoopRoomKind::Dm, _, _) => {
                let agent = members[0].clone();
                let (ok, fail) = execute_agent_batch(
                    config,
                    store,
                    &room,
                    &session_id,
                    &run_id,
                    user_msg.id,
                    &workspace_root,
                    &history,
                    request.user_name.as_deref(),
                    request.fast_mode,
                    vec![(agent, prompt.clone(), None)],
                    approve.clone(),
                    emit.clone(),
                )
                .await;
                Ok((ok, fail))
            }
            (CoopRoomKind::Channel, MentionTarget::Handles(handles), _) => {
                let targeted: Vec<(CoopAgent, String, Option<CoopDelegationTask>)> = handles
                    .iter()
                    .filter_map(|h| {
                        members
                            .iter()
                            .find(|m| m.handle.eq_ignore_ascii_case(h))
                            .cloned()
                    })
                    .map(|agent| (agent, prompt.clone(), None))
                    .collect();
                let (ok, fail) = execute_agent_batch(
                    config,
                    store,
                    &room,
                    &session_id,
                    &run_id,
                    user_msg.id,
                    &workspace_root,
                    &history,
                    request.user_name.as_deref(),
                    request.fast_mode,
                    targeted,
                    approve.clone(),
                    emit.clone(),
                )
                .await;
                Ok((ok, fail))
            }
            (CoopRoomKind::Channel, MentionTarget::All, _) => {
                let tasks: Vec<CoopDelegationTask> = members
                    .iter()
                    .map(|agent| CoopDelegationTask {
                        id: format!("del-{}", Uuid::new_v4().simple()),
                        run_id: run_id.clone(),
                        agent_id: agent.id.clone(),
                        agent_handle: agent.handle.clone(),
                        agent_name: agent.name.clone(),
                        instruction: prompt.clone(),
                        status: CoopRunStatus::Queued,
                        summary: None,
                        elapsed_ms: None,
                    })
                    .collect();
                for t in &tasks {
                    let _ = store.save_delegation_in_session(&room.id, Some(&session_id), t);
                }
                emit(CoopEvent::DelegationPlanned {
                    run_id: run_id.clone(),
                    room_id: room.id.clone(),
                    lead_agent_id: room.lead_agent_id.clone(),
                    tasks: tasks.clone(),
                });
                let batch = members
                    .iter()
                    .cloned()
                    .zip(tasks.into_iter())
                    .map(|(agent, task)| (agent, prompt.clone(), Some(task)))
                    .collect();
                let (ok, fail) = execute_agent_batch(
                    config,
                    store,
                    &room,
                    &session_id,
                    &run_id,
                    user_msg.id,
                    &workspace_root,
                    &history,
                    request.user_name.as_deref(),
                    request.fast_mode,
                    batch,
                    approve.clone(),
                    emit.clone(),
                )
                .await;
                Ok((ok, fail))
            }
            (CoopRoomKind::Channel, MentionTarget::None, CoopRoutingMode::Lead) => {
                run_lead_mode(
                    config,
                    store,
                    &room,
                    &session_id,
                    &members,
                    &run_id,
                    user_msg.id,
                    &workspace_root,
                    &history,
                    &prompt,
                    request.user_name.as_deref(),
                    request.fast_mode,
                    approve.clone(),
                    emit.clone(),
                )
                .await
            }
            (CoopRoomKind::Channel, MentionTarget::None, CoopRoutingMode::Broadcast) => {
                run_broadcast_mode(
                    config,
                    store,
                    &room,
                    &session_id,
                    &members,
                    &run_id,
                    user_msg.id,
                    &workspace_root,
                    &history,
                    &prompt,
                    request.user_name.as_deref(),
                    request.fast_mode,
                    approve.clone(),
                    emit.clone(),
                )
                .await
            }
        };
        (res, run_control::cancelled())
    })
    .await;

    let (status, completed, failed) = match outcome {
        Ok((ok, fail)) => {
            let st = if was_cancelled {
                CoopRunStatus::Cancelled
            } else if fail > 0 && ok == 0 {
                CoopRunStatus::Failed
            } else {
                CoopRunStatus::Completed
            };
            (st, ok, fail)
        }
        Err(err) => {
            emit(CoopEvent::Error {
                run_id: Some(run_id.clone()),
                room_id: room.id.clone(),
                message: err.clone(),
            });
            let _ = store.finish_run(&run_id, CoopRunStatus::Failed);
            emit(CoopEvent::RunFinished {
                run_id: run_id.clone(),
                room_id: room.id.clone(),
                status: CoopRunStatus::Failed,
                completed_agents: 0,
                failed_agents: 1,
            });
            return Err(err);
        }
    };

    let _ = store.finish_run(&run_id, status);
    emit(CoopEvent::RunFinished {
        run_id: run_id.clone(),
        room_id: room.id.clone(),
        status,
        completed_agents: completed,
        failed_agents: failed,
    });
    Ok(run_id)
}

#[allow(clippy::too_many_arguments)]
async fn run_lead_mode<Approve, Emit>(
    config: &MintConfig,
    store: &CoopStore,
    room: &CoopRoom,
    session_id: &str,
    members: &[CoopAgent],
    run_id: &str,
    trigger_message_id: i64,
    workspace_root: &Path,
    history: &[CoopMessage],
    prompt: &str,
    user_name: Option<&str>,
    fast_mode: bool,
    approve: Arc<Approve>,
    emit: Arc<Emit>,
) -> Result<(usize, usize), String>
where
    Approve: Fn(&CoopAgent, &str, &AgentApproval) -> Result<ApprovalOutcome, String>
        + Send
        + Sync
        + 'static,
    Emit: Fn(CoopEvent) + Send + Sync + 'static,
{
    let lead = resolve_lead_agent(room, members).clone();

    let teammates: Vec<CoopAgent> = members
        .iter()
        .filter(|m| m.id != lead.id)
        .cloned()
        .collect();

    let roster_block = format_roster_for_prompt(&teammates);
    let lead_extra_prompt = if teammates.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n[Co-op Team Lead Instructions]\n\
            You are leading the '#{room_name}' channel. Your available teammates are:\n\
            {roster_block}\n\
            1. Reply concisely to the user in the channel explaining your plan or answer.\n\
            2. If any teammates should act on this request in parallel, append a single block at the very end of your reply:\n\
            <coop_delegate>[{{\"agent\":\"handle\",\"task\":\"clear, self-contained instruction for that teammate\"}}]</coop_delegate>\n\
            3. Only delegate to teammates whose role fits the work. If you can answer completely yourself, omit <coop_delegate>.",
            room_name = room.name
        )
    };

    let (lead_ok, lead_raw_reply) = {
        let lead_perms = AgentPermissions::from_tools(lead.tools.as_deref());
        let _lead_write_permit = if lead_perms.is_write_capable() {
            workspace_write_semaphore(workspace_root)
                .acquire_owned()
                .await
                .ok()
        } else {
            None
        };
        execute_single_agent(
            config,
            store,
            room,
            session_id,
            run_id,
            trigger_message_id,
            workspace_root,
            history,
            &lead,
            prompt,
            Some(&lead_extra_prompt),
            None,
            user_name,
            fast_mode,
            true, // strip <coop_delegate> before finalizing saved display message
            approve.clone(),
            emit.clone(),
        )
        .await
    };

    let mut completed = usize::from(lead_ok);
    let mut failed = usize::from(!lead_ok);

    if !lead_ok || teammates.is_empty() || run_control::cancelled() {
        return Ok((completed, failed));
    }

    let (_, assignments) = extract_lead_delegations(&lead_raw_reply);
    let mut batch: Vec<(CoopAgent, String, Option<CoopDelegationTask>)> = Vec::new();
    let mut planned_tasks: Vec<CoopDelegationTask> = Vec::new();

    for assignment in assignments {
        if let Some(teammate) = teammates
            .iter()
            .find(|t| t.handle.eq_ignore_ascii_case(&assignment.agent))
            .cloned()
        {
            let task = CoopDelegationTask {
                id: format!("del-{}", Uuid::new_v4().simple()),
                run_id: run_id.to_string(),
                agent_id: teammate.id.clone(),
                agent_handle: teammate.handle.clone(),
                agent_name: teammate.name.clone(),
                instruction: assignment.task.clone(),
                status: CoopRunStatus::Queued,
                summary: None,
                elapsed_ms: None,
            };
            let _ = store.save_delegation_in_session(&room.id, Some(session_id), &task);
            planned_tasks.push(task.clone());
            batch.push((teammate, assignment.task, Some(task)));
        }
    }

    if batch.is_empty() {
        return Ok((completed, failed));
    }

    emit(CoopEvent::DelegationPlanned {
        run_id: run_id.to_string(),
        room_id: room.id.clone(),
        lead_agent_id: Some(lead.id.clone()),
        tasks: planned_tasks,
    });

    // Reload recent history from THIS session only so teammates see the Lead's reply without cross-session bleed!
    let updated_history = store
        .list_messages_for_session(&room.id, Some(session_id), 24)
        .unwrap_or_else(|_| history.to_vec());
    let (w_ok, w_fail) = execute_agent_batch(
        config,
        store,
        room,
        session_id,
        run_id,
        trigger_message_id,
        workspace_root,
        &updated_history,
        user_name,
        fast_mode,
        batch,
        approve,
        emit,
    )
    .await;

    completed += w_ok;
    failed += w_fail;
    Ok((completed, failed))
}

#[allow(clippy::too_many_arguments)]
async fn run_broadcast_mode<Approve, Emit>(
    config: &MintConfig,
    store: &CoopStore,
    room: &CoopRoom,
    session_id: &str,
    members: &[CoopAgent],
    run_id: &str,
    trigger_message_id: i64,
    workspace_root: &Path,
    history: &[CoopMessage],
    prompt: &str,
    user_name: Option<&str>,
    fast_mode: bool,
    approve: Arc<Approve>,
    emit: Arc<Emit>,
) -> Result<(usize, usize), String>
where
    Approve: Fn(&CoopAgent, &str, &AgentApproval) -> Result<ApprovalOutcome, String>
        + Send
        + Sync
        + 'static,
    Emit: Fn(CoopEvent) + Send + Sync + 'static,
{
    let selected = route_broadcast_agents(config, room, members, history, prompt).await;

    // Resolve router handles against actual room members first so hallucinated
    // handles fall back to the room's Lead/first member instead of producing silence.
    let mut resolved: Vec<(CoopAgent, String)> = Vec::new();
    for item in selected {
        if let Some(member) = members
            .iter()
            .find(|m| m.handle.eq_ignore_ascii_case(&item.agent))
            .cloned()
        {
            if !resolved.iter().any(|(m, _)| m.id == member.id) {
                resolved.push((member, item.task));
            }
        }
    }
    if resolved.is_empty() {
        let fallback = resolve_lead_agent(room, members).clone();
        resolved.push((fallback, prompt.to_string()));
    }

    let mut planned_tasks = Vec::new();
    let mut batch = Vec::new();
    for (member, task_text) in resolved {
        let task = CoopDelegationTask {
            id: format!("del-{}", Uuid::new_v4().simple()),
            run_id: run_id.to_string(),
            agent_id: member.id.clone(),
            agent_handle: member.handle.clone(),
            agent_name: member.name.clone(),
            instruction: task_text.clone(),
            status: CoopRunStatus::Queued,
            summary: None,
            elapsed_ms: None,
        };
        let _ = store.save_delegation_in_session(&room.id, Some(session_id), &task);
        planned_tasks.push(task.clone());
        batch.push((member, task_text, Some(task)));
    }

    if planned_tasks.len() > 1 {
        emit(CoopEvent::DelegationPlanned {
            run_id: run_id.to_string(),
            room_id: room.id.clone(),
            lead_agent_id: None,
            tasks: planned_tasks,
        });
    }

    let (ok, fail) = execute_agent_batch(
        config,
        store,
        room,
        session_id,
        run_id,
        trigger_message_id,
        workspace_root,
        history,
        user_name,
        fast_mode,
        batch,
        approve,
        emit,
    )
    .await;

    Ok((ok, fail))
}

async fn route_broadcast_agents(
    config: &MintConfig,
    room: &CoopRoom,
    members: &[CoopAgent],
    history: &[CoopMessage],
    prompt: &str,
) -> Vec<PlannedAssignment> {
    if members.len() <= 1 {
        return members
            .first()
            .map(|m| {
                vec![PlannedAssignment {
                    agent: m.handle.clone(),
                    task: prompt.to_string(),
                }]
            })
            .unwrap_or_default();
    }

    let router_agent = room
        .lead_agent_id
        .as_deref()
        .and_then(|id| members.iter().find(|m| m.id == id))
        .unwrap_or(&members[0]);
    let router_cfg = config_for_agent(config, router_agent);
    let roster_block = format_roster_for_prompt(members);
    let recent_ctx = format_room_history(history, 6);

    let system = "You are a fast channel message router for a multi-agent Co-op room. \
        Select ONLY the agents whose role genuinely matches the user's message. \
        Non-relevant agents must NOT be selected so we do not waste tokens. \
        Return strict JSON array only: [{\"agent\":\"handle\",\"task\":\"specific focus for this agent\"}]. \
        Always select at least 1 agent and at most 4 agents.";

    let user_msg = format!(
        "Channel: #{name} ({topic})\n\
         Team members:\n{roster_block}\n\
         Recent messages:\n{recent_ctx}\n\
         New user message:\n{prompt}\n\n\
         Respond with JSON array only.",
        name = room.name,
        topic = room.topic,
    );

    let req = ChatRequest {
        message: user_msg,
        system_instruction: system.to_string(),
        temperature: Some(0.1),
        max_tokens: Some(400),
        thinking_enabled: Some(false),
        thinking_effort: Some("low".to_string()),
        ..Default::default()
    };

    match send_chat_with_fallback(&router_cfg, &req).await {
        Ok((resp, _)) => parse_assignments_json(&resp.text),
        Err(_) => Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_agent_batch<Approve, Emit>(
    config: &MintConfig,
    store: &CoopStore,
    room: &CoopRoom,
    session_id: &str,
    run_id: &str,
    trigger_message_id: i64,
    workspace_root: &Path,
    history: &[CoopMessage],
    user_name: Option<&str>,
    fast_mode: bool,
    jobs: Vec<(CoopAgent, String, Option<CoopDelegationTask>)>,
    approve: Arc<Approve>,
    emit: Arc<Emit>,
) -> (usize, usize)
where
    Approve: Fn(&CoopAgent, &str, &AgentApproval) -> Result<ApprovalOutcome, String>
        + Send
        + Sync
        + 'static,
    Emit: Fn(CoopEvent) + Send + Sync + 'static,
{
    let max_parallel = usize::from(config.swarm_max_parallel.clamp(1, 8));
    let write_sem = workspace_write_semaphore(workspace_root);

    let results: Vec<bool> = stream::iter(jobs)
        .map(|(agent, instruction, delegation)| {
            let cfg = config.clone();
            let st = store.clone();
            let rm = room.clone();
            let sid = session_id.to_string();
            let rid = run_id.to_string();
            let root = workspace_root.to_path_buf();
            let hist = history.to_vec();
            let uname = user_name.map(ToString::to_string);
            let approve_cb = approve.clone();
            let emit_cb = emit.clone();
            let sem = write_sem.clone();

            async move {
                let perms = AgentPermissions::from_tools(agent.tools.as_deref());
                let _write_permit = if perms.is_write_capable() {
                    sem.acquire_owned().await.ok()
                } else {
                    None
                };
                if run_control::cancelled() {
                    if let Some(mut task) = delegation {
                        task.status = CoopRunStatus::Cancelled;
                        let _ = st.save_delegation_in_session(&rm.id, Some(&sid), &task);
                        emit_cb(CoopEvent::DelegationUpdated {
                            run_id: rid.clone(),
                            room_id: rm.id.clone(),
                            task,
                        });
                    }
                    return false;
                }
                let (ok, _) = execute_single_agent(
                    &cfg,
                    &st,
                    &rm,
                    &sid,
                    &rid,
                    trigger_message_id,
                    &root,
                    &hist,
                    &agent,
                    &instruction,
                    None,
                    delegation,
                    uname.as_deref(),
                    fast_mode,
                    false,
                    approve_cb,
                    emit_cb,
                )
                .await;
                ok
            }
        })
        .buffer_unordered(max_parallel)
        .collect()
        .await;

    let ok_count = results.iter().filter(|&&ok| ok).count();
    let fail_count = results.len().saturating_sub(ok_count);
    (ok_count, fail_count)
}

#[allow(clippy::too_many_arguments)]
async fn execute_single_agent<Approve, Emit>(
    config: &MintConfig,
    store: &CoopStore,
    room: &CoopRoom,
    session_id: &str,
    run_id: &str,
    trigger_message_id: i64,
    workspace_root: &Path,
    history: &[CoopMessage],
    agent: &CoopAgent,
    instruction: &str,
    extra_system_prompt: Option<&str>,
    mut delegation: Option<CoopDelegationTask>,
    user_name: Option<&str>,
    fast_mode: bool,
    strip_delegate_tag: bool,
    approve: Arc<Approve>,
    emit: Arc<Emit>,
) -> (bool, String)
where
    Approve: Fn(&CoopAgent, &str, &AgentApproval) -> Result<ApprovalOutcome, String>
        + Send
        + Sync
        + 'static,
    Emit: Fn(CoopEvent) + Send + Sync + 'static,
{
    let started_at = Instant::now();
    let agent_cfg = config_for_agent(config, agent);
    let provider_name = agent_cfg.ai_provider.clone();
    let model_name = agent_cfg.active_model().to_string();

    if let Some(ref mut task) = delegation {
        task.status = CoopRunStatus::Running;
        let _ = store.save_delegation_in_session(&room.id, Some(session_id), task);
        emit(CoopEvent::DelegationUpdated {
            run_id: run_id.to_string(),
            room_id: room.id.clone(),
            task: task.clone(),
        });
    }

    let msg_row = match store.insert_agent_message_in_session(
        &room.id,
        session_id,
        run_id,
        agent,
        &provider_name,
        &model_name,
        Some(trigger_message_id),
    ) {
        Ok(m) => m,
        Err(err) => {
            emit(CoopEvent::Error {
                run_id: Some(run_id.to_string()),
                room_id: room.id.clone(),
                message: format!("Failed to persist Co-op message for {}: {err}", agent.name),
            });
            return (false, String::new());
        }
    };

    emit(CoopEvent::AgentStarted {
        run_id: run_id.to_string(),
        room_id: room.id.clone(),
        message: msg_row.clone(),
        task_id: delegation.as_ref().map(|d| d.id.clone()),
    });

    let mut persona_prompt = format!(
        "You are {name} (@{handle}), role: {role}, participating in Co-op {kind} '#{room_name}'.\n{base}",
        name = agent.name,
        handle = agent.handle,
        role = agent.role,
        kind = if room.kind == CoopRoomKind::Dm {
            "direct message"
        } else {
            "channel"
        },
        room_name = room.name,
        base = agent.system_prompt,
    );
    if let Some(extra) = extra_system_prompt {
        persona_prompt.push_str(extra);
    }

    let room_context = format_room_history(history, 14);
    let task_prompt = if room_context.is_empty() {
        instruction.to_string()
    } else {
        format!(
            "[Recent Co-op #{room_name} conversation]\n{room_context}\n\n[Your current assignment]\n{instruction}",
            room_name = room.name
        )
    };

    let perms = AgentPermissions::from_tools(agent.tools.as_deref());
    let agent_chat_id = format!(
        "{}::session::{}::subagent::{}::{}",
        coop_room_chat_id(&room.id),
        session_id,
        agent.id,
        run_id
    );

    let progress_log: Arc<Mutex<Vec<AgentProgress>>> = Arc::new(Mutex::new(Vec::new()));
    let streamed_text: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let delegate_filter: Arc<Mutex<DelegateStreamFilter>> =
        Arc::new(Mutex::new(DelegateStreamFilter::default()));

    let p_log = progress_log.clone();
    let p_emit = emit.clone();
    let p_run = run_id.to_string();
    let p_room = room.id.clone();
    let p_msg_id = msg_row.id;
    let p_agent_id = agent.id.clone();

    let c_text = streamed_text.clone();
    let c_filter = delegate_filter.clone();
    let c_emit = emit.clone();
    let c_run = run_id.to_string();
    let c_room = room.id.clone();
    let c_msg_id = msg_row.id;
    let c_agent_id = agent.id.clone();

    let a_agent = agent.clone();
    let a_run = run_id.to_string();
    let a_approve = approve.clone();

    let loop_result = scope_permissions(
        Some(perms),
        scope_system_prompt_override(
            Some(persona_prompt),
            orchestrate_agent_loop(
                &agent_cfg,
                &task_prompt,
                workspace_root,
                None,
                None,
                None,
                Some(&agent_chat_id),
                Some(&agent.id),
                user_name,
                None,
                fast_mode,
                false,
                move |approval| a_approve(&a_agent, &a_run, approval),
                move |ev| {
                    if let Ok(mut guard) = p_log.lock() {
                        guard.push(ev.clone());
                    }
                    p_emit(CoopEvent::AgentProgress {
                        run_id: p_run.clone(),
                        room_id: p_room.clone(),
                        message_id: p_msg_id,
                        agent_id: p_agent_id.clone(),
                        progress: ev,
                    });
                },
                move |delta| {
                    if let Ok(mut guard) = c_text.lock() {
                        guard.push_str(&delta);
                    }
                    let visible = if strip_delegate_tag {
                        c_filter
                            .lock()
                            .map(|mut f| f.push(&delta))
                            .unwrap_or_default()
                    } else {
                        delta
                    };
                    if !visible.is_empty() {
                        c_emit(CoopEvent::AgentChunk {
                            run_id: c_run.clone(),
                            room_id: c_room.clone(),
                            message_id: c_msg_id,
                            agent_id: c_agent_id.clone(),
                            delta: visible,
                        });
                    }
                },
            ),
        ),
    )
    .await;

    if strip_delegate_tag && let Ok(mut f) = delegate_filter.lock() {
        let tail = f.finish();
        if !tail.is_empty() {
            emit(CoopEvent::AgentChunk {
                run_id: run_id.to_string(),
                room_id: room.id.clone(),
                message_id: msg_row.id,
                agent_id: agent.id.clone(),
                delta: tail,
            });
        }
    }

    let elapsed_ms = started_at.elapsed().as_millis() as u64;
    let compacted_activity = progress_log
        .lock()
        .ok()
        .map(|g| compact_agent_progress(&g))
        .filter(|items| !items.is_empty())
        .and_then(|items| serde_json::to_string(&items).ok());

    match loop_result {
        Ok(res) => {
            let raw_final = if res.summary.trim().is_empty() {
                streamed_text.lock().map(|g| g.clone()).unwrap_or_default()
            } else {
                res.summary.clone()
            };
            let display_content = if strip_delegate_tag {
                let (clean, delegated) = extract_lead_delegations(&raw_final);
                if !clean.is_empty() {
                    clean
                } else if !delegated.is_empty() {
                    let handles: Vec<String> =
                        delegated.iter().map(|d| format!("@{}", d.agent)).collect();
                    format!("Delegated tasks to {}.", handles.join(", "))
                } else {
                    raw_final.clone()
                }
            } else {
                raw_final.clone()
            };

            let updated = store
                .finish_agent_message(
                    msg_row.id,
                    &display_content,
                    CoopRunStatus::Completed,
                    &res.provider,
                    &res.model,
                    compacted_activity.as_deref(),
                )
                .unwrap_or(msg_row);

            if let Some(mut task) = delegation {
                task.status = CoopRunStatus::Completed;
                task.elapsed_ms = Some(elapsed_ms);
                task.summary = Some(display_content.chars().take(180).collect());
                let _ = store.save_delegation_in_session(&room.id, Some(session_id), &task);
                emit(CoopEvent::DelegationUpdated {
                    run_id: run_id.to_string(),
                    room_id: room.id.clone(),
                    task,
                });
            }

            emit(CoopEvent::AgentFinished {
                run_id: run_id.to_string(),
                room_id: room.id.clone(),
                message: updated,
                elapsed_ms,
                error: None,
            });
            (true, raw_final)
        }
        Err(err) => {
            let status = if run_control::cancelled() {
                CoopRunStatus::Cancelled
            } else {
                CoopRunStatus::Failed
            };
            let err_msg = err.to_string();
            let fallback_content = if status == CoopRunStatus::Cancelled {
                "*(Cancelled)*".to_string()
            } else {
                format!("Error: {err_msg}")
            };
            let updated = store
                .finish_agent_message(
                    msg_row.id,
                    &fallback_content,
                    status,
                    &provider_name,
                    &model_name,
                    compacted_activity.as_deref(),
                )
                .unwrap_or(msg_row);

            if let Some(mut task) = delegation {
                task.status = status;
                task.elapsed_ms = Some(elapsed_ms);
                task.summary = Some(err_msg.chars().take(180).collect());
                let _ = store.save_delegation_in_session(&room.id, Some(session_id), &task);
                emit(CoopEvent::DelegationUpdated {
                    run_id: run_id.to_string(),
                    room_id: room.id.clone(),
                    task,
                });
            }

            emit(CoopEvent::AgentFinished {
                run_id: run_id.to_string(),
                room_id: room.id.clone(),
                message: updated,
                elapsed_ms,
                error: Some(err_msg),
            });
            (false, String::new())
        }
    }
}

pub fn config_for_agent(base: &MintConfig, agent: &CoopAgent) -> MintConfig {
    let mut cfg = base.clone();
    // Prevent legacy sequential Planner->Coder->Reviewer pipeline from hijacking Co-op agents.
    cfg.enable_agent_collaboration = false;
    if let Some(ref provider) = agent.provider
        && !provider.trim().is_empty()
    {
        cfg.ai_provider = provider.trim().to_string();
    }
    if let Some(ref model) = agent.model
        && !model.trim().is_empty()
    {
        let p = cfg.ai_provider.clone();
        cfg.set_model_for_provider(&p, model.trim());
    }
    cfg
}

/// The folder a turn in `room_id` works in, for deciding its approvals.
pub fn coop_workspace_root(
    store: &CoopStore,
    room_id: &str,
    override_path: Option<&str>,
) -> PathBuf {
    match store.get_room(room_id) {
        Ok(Some(room)) => resolve_workspace_root(&room, override_path),
        _ => PathBuf::from(override_path.unwrap_or(".")),
    }
}

fn resolve_workspace_root(room: &CoopRoom, override_path: Option<&str>) -> PathBuf {
    override_path
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(room.workspace_path.as_deref())
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn format_roster_for_prompt(agents: &[CoopAgent]) -> String {
    agents
        .iter()
        .map(|a| {
            let access = if AgentPermissions::from_tools(a.tools.as_deref()).is_write_capable() {
                "read/write + shell"
            } else {
                "read-only + web"
            };
            format!(
                "- @{handle} ({name} · {role} · {access}): {summary}",
                handle = a.handle,
                name = a.name,
                role = a.role,
                summary = a
                    .system_prompt
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(160)
                    .collect::<String>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn format_room_history(history: &[CoopMessage], max_entries: usize) -> String {
    let start = history.len().saturating_sub(max_entries);
    history[start..]
        .iter()
        .filter(|m| !m.content.trim().is_empty())
        .map(|m| {
            let speaker = match m.sender_kind {
                CoopSenderKind::User => "User".to_string(),
                CoopSenderKind::System => "System".to_string(),
                CoopSenderKind::Agent => format!(
                    "{} ({})",
                    m.agent_name.as_deref().unwrap_or("Agent"),
                    m.agent_role.as_deref().unwrap_or("Agent")
                ),
            };
            let snippet: String = m.content.chars().take(600).collect();
            format!("[{speaker}]: {snippet}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}
