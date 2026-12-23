//! Process-wide interactive & background subagent session manager.
//!
//! Deep module owning:
//! - Background async subagent spawning (non-blocking for the parent chat)
//! - Individual per-subagent cancellation (`stop(subagent_id)`) without killing siblings/parent
//! - Live event buffering & pub/sub (`ThinkingDelta`, `ExtendedThinking`, `ToolStart`/`ToolEnd`, messages)
//! - Interactive mid-run steering queue & post-completion follow-up conversations (`send_message`)
//! - Parent wake-up completion notices when background subagents finish

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::MintConfig;
use crate::orchestration::{
    AgentApproval, AgentProgress, ApprovalOutcome, compact_agent_progress, orchestrate_agent_loop,
    run_control, scope_system_prompt_override,
};
use crate::swarm::{
    AgentPermissions, AgentStatus, DEFAULT_BASE, LabelAllocator, SwarmTask, cap_dossier,
    sanitize_label, scope_permissions, summary_preview,
};

const MAX_BUFFERED_PROGRESS: usize = 600;
const MAX_SESSIONS_PER_CHAT: usize = 32;
const BROADCAST_CAPACITY: usize = 1024;

pub static SUBAGENT_MANAGER: LazyLock<SubagentManager> = LazyLock::new(SubagentManager::new);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SubagentMessage {
    pub id: String,
    /// `"parent"` | `"user"` | `"assistant"` | `"system"`
    pub role: String,
    pub content: String,
    pub created_at_ms: u64,
    #[serde(default)]
    pub queued: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentSessionSnapshot {
    pub subagent_id: String,
    pub parent_chat_id: String,
    pub label: String,
    pub profile: String,
    pub task: String,
    /// `"running"` | `"completed"` | `"failed"` | `"cancelled"`
    pub status: String,
    pub background: bool,
    pub elapsed_ms: u64,
    pub steps: u32,
    pub summary_preview: String,
    pub queued_count: usize,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentSessionDetail {
    #[serde(flatten)]
    pub snapshot: SubagentSessionSnapshot,
    pub messages: Vec<SubagentMessage>,
    pub progress: Vec<AgentProgress>,
    pub queued_messages: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentCompletionNotice {
    pub subagent_id: String,
    pub parent_chat_id: String,
    pub label: String,
    pub profile: String,
    pub status: String,
    pub elapsed_ms: u64,
    pub steps: u32,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SubagentLiveEvent {
    Started {
        #[serde(rename = "parentChatId")]
        parent_chat_id: String,
        snapshot: SubagentSessionSnapshot,
    },
    Progress {
        #[serde(rename = "parentChatId")]
        parent_chat_id: String,
        #[serde(rename = "subagentId")]
        subagent_id: String,
        label: String,
        progress: AgentProgress,
    },
    MessageAdded {
        #[serde(rename = "parentChatId")]
        parent_chat_id: String,
        #[serde(rename = "subagentId")]
        subagent_id: String,
        message: SubagentMessage,
    },
    StatusChanged {
        #[serde(rename = "parentChatId")]
        parent_chat_id: String,
        snapshot: SubagentSessionSnapshot,
    },
    Completed {
        #[serde(rename = "parentChatId")]
        parent_chat_id: String,
        snapshot: SubagentSessionSnapshot,
        notice: SubagentCompletionNotice,
    },
}

struct SubagentSessionRecord {
    subagent_id: String,
    parent_chat_id: String,
    label: String,
    profile: String,
    task: String,
    system_prompt: String,
    workspace_root: PathBuf,
    permissions: AgentPermissions,
    provider: Option<String>,
    model: Option<String>,
    sandbox: Option<String>,
    status: String,
    background: bool,
    started_at: Instant,
    elapsed_ms: u64,
    steps: u32,
    summary_preview: String,
    messages: Vec<SubagentMessage>,
    progress: Vec<AgentProgress>,
    queued_messages: VecDeque<String>,
    created_at_ms: u64,
    updated_at_ms: u64,
}

impl SubagentSessionRecord {
    fn snapshot(&self) -> SubagentSessionSnapshot {
        let elapsed_ms = if self.status == "running" {
            self.started_at.elapsed().as_millis() as u64
        } else {
            self.elapsed_ms
        };
        SubagentSessionSnapshot {
            subagent_id: self.subagent_id.clone(),
            parent_chat_id: self.parent_chat_id.clone(),
            label: self.label.clone(),
            profile: self.profile.clone(),
            task: self.task.clone(),
            status: self.status.clone(),
            background: self.background,
            elapsed_ms,
            steps: self.steps,
            summary_preview: self.summary_preview.clone(),
            queued_count: self.queued_messages.len(),
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
        }
    }

    fn detail(&self) -> SubagentSessionDetail {
        SubagentSessionDetail {
            snapshot: self.snapshot(),
            messages: self.messages.clone(),
            progress: self.progress.clone(),
            queued_messages: self.queued_messages.iter().cloned().collect(),
        }
    }
}

pub struct SubagentManager {
    sessions: Mutex<HashMap<String, SubagentSessionRecord>>,
    pending_completions: Mutex<HashMap<String, VecDeque<SubagentCompletionNotice>>>,
    events_tx: broadcast::Sender<SubagentLiveEvent>,
}

impl SubagentManager {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            sessions: Mutex::new(HashMap::new()),
            pending_completions: Mutex::new(HashMap::new()),
            events_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SubagentLiveEvent> {
        self.events_tx.subscribe()
    }

    fn broadcast(&self, event: SubagentLiveEvent) {
        let _ = self.events_tx.send(event);
    }

    /// Registers a synchronous `dispatch_agents` subagent so users can inspect its
    /// live thinking, stop it individually, or send follow-up messages after it finishes.
    #[allow(clippy::too_many_arguments)]
    pub fn register_sync_session(
        &self,
        subagent_id: String,
        parent_chat_id: String,
        label: String,
        profile: String,
        task: String,
        system_prompt: String,
        workspace_root: PathBuf,
        permissions: AgentPermissions,
        provider: Option<String>,
        model: Option<String>,
        sandbox: Option<String>,
    ) -> SubagentSessionSnapshot {
        let now = now_ms();
        let initial_msg = SubagentMessage {
            id: format!("msg-{}", Uuid::new_v4().simple()),
            role: "parent".into(),
            content: task.clone(),
            created_at_ms: now,
            queued: false,
        };
        let record = SubagentSessionRecord {
            subagent_id: subagent_id.clone(),
            parent_chat_id: parent_chat_id.clone(),
            label,
            profile,
            task,
            system_prompt,
            workspace_root,
            permissions,
            provider,
            model,
            sandbox,
            status: "running".into(),
            background: false,
            started_at: Instant::now(),
            elapsed_ms: 0,
            steps: 1,
            summary_preview: String::new(),
            messages: vec![initial_msg],
            progress: Vec::new(),
            queued_messages: VecDeque::new(),
            created_at_ms: now,
            updated_at_ms: now,
        };
        let snapshot = record.snapshot();
        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard.insert(subagent_id, record);
            prune_old_sessions(&mut guard, &parent_chat_id);
        }
        self.broadcast(SubagentLiveEvent::Started {
            parent_chat_id,
            snapshot: snapshot.clone(),
        });
        snapshot
    }

    pub fn record_progress(&self, subagent_id: &str, event: AgentProgress) {
        let mut parent_chat_id = None;
        let mut label = None;
        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(rec) = guard.get_mut(subagent_id) {
                if matches!(event, AgentProgress::ToolStart { .. }) {
                    rec.steps = rec.steps.saturating_add(1);
                }
                rec.updated_at_ms = now_ms();
                if rec.progress.len() >= MAX_BUFFERED_PROGRESS {
                    rec.progress = compact_agent_progress(&rec.progress);
                }
                rec.progress.push(event.clone());
                parent_chat_id = Some(rec.parent_chat_id.clone());
                label = Some(rec.label.clone());
            }
        }
        if let (Some(parent_chat_id), Some(label)) = (parent_chat_id, label) {
            self.broadcast(SubagentLiveEvent::Progress {
                parent_chat_id,
                subagent_id: subagent_id.to_string(),
                label,
                progress: event,
            });
        }
    }

    pub fn finish_sync_session(
        &self,
        subagent_id: &str,
        status: AgentStatus,
        elapsed_ms: u64,
        steps: u32,
        output_text: &str,
    ) {
        let mut snapshot = None;
        let mut parent_chat_id = None;
        let mut reply_msg = None;
        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(rec) = guard.get_mut(subagent_id) {
                rec.status = status.as_str().to_string();
                rec.elapsed_ms = elapsed_ms;
                rec.steps = steps.max(rec.steps);
                rec.summary_preview = summary_preview(output_text);
                rec.updated_at_ms = now_ms();
                rec.progress = compact_agent_progress(&rec.progress);
                if !output_text.trim().is_empty() {
                    let msg = SubagentMessage {
                        id: format!("msg-{}", Uuid::new_v4().simple()),
                        role: "assistant".into(),
                        content: output_text.to_string(),
                        created_at_ms: rec.updated_at_ms,
                        queued: false,
                    };
                    rec.messages.push(msg.clone());
                    reply_msg = Some(msg);
                }
                parent_chat_id = Some(rec.parent_chat_id.clone());
                snapshot = Some(rec.snapshot());
            }
        }
        if let (Some(parent_chat_id), Some(snapshot)) = (parent_chat_id, snapshot) {
            if let Some(message) = reply_msg {
                self.broadcast(SubagentLiveEvent::MessageAdded {
                    parent_chat_id: parent_chat_id.clone(),
                    subagent_id: subagent_id.to_string(),
                    message,
                });
            }
            self.broadcast(SubagentLiveEvent::StatusChanged {
                parent_chat_id,
                snapshot,
            });
        }
    }

    /// Spawns one or more async background subagents that run independently of the
    /// parent turn, stream live thinking/tool progress, accept steering messages,
    /// and publish completion notices to wake the parent chat when finished.
    pub fn spawn_background_batch(
        &self,
        parent_chat_id: &str,
        workspace_root: &Path,
        config: &MintConfig,
        tasks: Vec<SwarmTask>,
        plan_mode: bool,
    ) -> Vec<SubagentSessionSnapshot> {
        let mut labels = LabelAllocator::new();
        let mut spawned = Vec::new();

        for task in tasks {
            let instruction = task.instruction.trim().to_string();
            if instruction.is_empty() {
                continue;
            }
            let mut base = task
                .base
                .as_deref()
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .unwrap_or(DEFAULT_BASE)
                .to_string();
            if plan_mode {
                base = DEFAULT_BASE.to_string();
            }
            let role = task
                .role
                .as_deref()
                .map(str::trim)
                .filter(|r| !r.is_empty() && !r.eq_ignore_ascii_case("null"))
                .map(|r| r.chars().take(80).collect::<String>());
            let seed = [role.as_deref().unwrap_or(""), base.as_str()]
                .iter()
                .map(|s| sanitize_label(s))
                .find(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"))
                .unwrap_or_else(|| "agent".to_string());
            let label = labels.allocate(&seed);

            let def = crate::subagents::find_subagent(&base, Some(workspace_root))
                .or_else(|| crate::subagents::find_subagent(DEFAULT_BASE, Some(workspace_root)));
            let (profile, system_prompt, permissions, provider, model, sandbox) = match def {
                Some(d) => (
                    d.name.clone(),
                    d.system_prompt.clone(),
                    AgentPermissions::from_tools(d.tools.as_deref()),
                    d.provider.clone(),
                    d.model.clone(),
                    d.sandbox.clone(),
                ),
                None => (
                    base.clone(),
                    "You are a focused subagent. Investigate carefully and return a concise, verified report."
                        .to_string(),
                    AgentPermissions::from_tools(Some(&crate::coop::default_read_only_tools())),
                    None,
                    None,
                    None,
                ),
            };

            let short_id = &Uuid::new_v4().simple().to_string()[..8];
            let subagent_id = format!("{parent_chat_id}::subagent::{label}::{short_id}");
            let now = now_ms();
            let initial_msg = SubagentMessage {
                id: format!("msg-{}", Uuid::new_v4().simple()),
                role: "parent".into(),
                content: instruction.clone(),
                created_at_ms: now,
                queued: false,
            };

            let record = SubagentSessionRecord {
                subagent_id: subagent_id.clone(),
                parent_chat_id: parent_chat_id.to_string(),
                label: label.clone(),
                profile: profile.clone(),
                task: instruction.clone(),
                system_prompt,
                workspace_root: workspace_root.to_path_buf(),
                permissions,
                provider,
                model,
                sandbox,
                status: "running".into(),
                background: true,
                started_at: Instant::now(),
                elapsed_ms: 0,
                steps: 1,
                summary_preview: String::new(),
                messages: vec![initial_msg],
                progress: Vec::new(),
                queued_messages: VecDeque::new(),
                created_at_ms: now,
                updated_at_ms: now,
            };
            let snapshot = record.snapshot();
            {
                let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                guard.insert(subagent_id.clone(), record);
                prune_old_sessions(&mut guard, parent_chat_id);
            }
            self.broadcast(SubagentLiveEvent::Started {
                parent_chat_id: parent_chat_id.to_string(),
                snapshot: snapshot.clone(),
            });

            let cfg_clone = config.clone();
            let id_clone = subagent_id.clone();
            tokio::spawn(async move {
                SUBAGENT_MANAGER
                    .run_background_loop(id_clone, instruction, cfg_clone, true)
                    .await;
            });

            spawned.push(snapshot);
        }

        spawned
    }

    /// Stops ONLY this single subagent (cancelling its `run_control` token and any
    /// in-flight MCP calls) without touching sibling subagents or the parent chat.
    pub fn stop(&self, subagent_id: &str) -> bool {
        let cancelled = crate::cancel_agent(subagent_id);
        let mut updated_snapshot = None;
        let mut parent_chat_id = None;
        {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(rec) = guard.get_mut(subagent_id) {
                rec.queued_messages.clear();
                if rec.status == "running" {
                    rec.status = "cancelled".into();
                    rec.elapsed_ms = rec.started_at.elapsed().as_millis() as u64;
                    rec.updated_at_ms = now_ms();
                    parent_chat_id = Some(rec.parent_chat_id.clone());
                    updated_snapshot = Some(rec.snapshot());
                }
            }
        }
        if let (Some(parent_chat_id), Some(snapshot)) = (parent_chat_id, updated_snapshot) {
            self.broadcast(SubagentLiveEvent::StatusChanged {
                parent_chat_id,
                snapshot,
            });
            return true;
        }
        cancelled
    }

    /// Sends a steering or follow-up message directly to a subagent.
    /// - If the subagent is currently running: queues the message so it executes
    ///   immediately as a follow-up turn once the active pass completes.
    /// - If the subagent is finished/stopped: resumes it in the background with its
    ///   persisted conversation history.
    pub fn send_message(
        &self,
        subagent_id: &str,
        sender_role: &str,
        message: &str,
        config: &MintConfig,
    ) -> Result<SubagentSessionSnapshot, String> {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return Err("Message cannot be empty".into());
        }

        let (parent_chat_id, msg_record, should_spawn, snapshot) = {
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let rec = guard
                .get_mut(subagent_id)
                .ok_or_else(|| format!("Subagent '{subagent_id}' not found"))?;
            let is_running = rec.status == "running";
            let now = now_ms();
            let msg_record = SubagentMessage {
                id: format!("msg-{}", Uuid::new_v4().simple()),
                role: sender_role.to_string(),
                content: trimmed.to_string(),
                created_at_ms: now,
                queued: is_running,
            };
            rec.messages.push(msg_record.clone());
            rec.updated_at_ms = now;

            if is_running {
                rec.queued_messages.push_back(trimmed.to_string());
                (
                    rec.parent_chat_id.clone(),
                    msg_record,
                    false,
                    rec.snapshot(),
                )
            } else {
                rec.status = "running".into();
                rec.background = true;
                rec.started_at = Instant::now();
                (rec.parent_chat_id.clone(), msg_record, true, rec.snapshot())
            }
        };

        self.broadcast(SubagentLiveEvent::MessageAdded {
            parent_chat_id: parent_chat_id.clone(),
            subagent_id: subagent_id.to_string(),
            message: msg_record,
        });
        self.broadcast(SubagentLiveEvent::StatusChanged {
            parent_chat_id,
            snapshot: snapshot.clone(),
        });

        if should_spawn {
            let cfg_clone = config.clone();
            let id_clone = subagent_id.to_string();
            let prompt_clone = trimmed.to_string();
            let notify_parent = sender_role == "parent";
            tokio::spawn(async move {
                SUBAGENT_MANAGER
                    .run_background_loop(id_clone, prompt_clone, cfg_clone, notify_parent)
                    .await;
            });
        }

        Ok(snapshot)
    }

    pub fn list_for_chat(&self, parent_chat_id: &str) -> Vec<SubagentSessionSnapshot> {
        let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<SubagentSessionSnapshot> = guard
            .values()
            .filter(|r| r.parent_chat_id == parent_chat_id)
            .map(SubagentSessionRecord::snapshot)
            .collect();
        list.sort_by_key(|s| s.created_at_ms);
        list
    }

    pub fn get(&self, subagent_id: &str) -> Option<SubagentSessionDetail> {
        let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(subagent_id).map(SubagentSessionRecord::detail)
    }

    pub fn find_by_label_or_id(
        &self,
        parent_chat_id: &str,
        query: &str,
    ) -> Option<SubagentSessionDetail> {
        let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(exact) = guard.get(query) {
            return Some(exact.detail());
        }
        guard
            .values()
            .filter(|r| r.parent_chat_id == parent_chat_id && r.label.eq_ignore_ascii_case(query))
            .max_by_key(|r| r.created_at_ms)
            .map(SubagentSessionRecord::detail)
    }

    pub fn take_pending_completions(&self, parent_chat_id: &str) -> Vec<SubagentCompletionNotice> {
        let mut guard = self
            .pending_completions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .remove(parent_chat_id)
            .map(|q| q.into_iter().collect())
            .unwrap_or_default()
    }

    pub fn running_count(&self, parent_chat_id: &str) -> usize {
        let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .values()
            .filter(|r| r.parent_chat_id == parent_chat_id && r.status == "running")
            .count()
    }

    async fn run_background_loop(
        &self,
        subagent_id: String,
        initial_prompt: String,
        base_config: MintConfig,
        notify_parent_on_finish: bool,
    ) {
        let mut current_prompt = initial_prompt;

        loop {
            let Some((
                parent_chat_id,
                label,
                profile,
                system_prompt,
                workspace_root,
                permissions,
                provider,
                model,
                sandbox,
            )) = ({
                let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                guard.get(&subagent_id).map(|r| {
                    (
                        r.parent_chat_id.clone(),
                        r.label.clone(),
                        r.profile.clone(),
                        r.system_prompt.clone(),
                        r.workspace_root.clone(),
                        r.permissions.clone(),
                        r.provider.clone(),
                        r.model.clone(),
                        r.sandbox.clone(),
                    )
                })
            })
            else {
                return;
            };

            let mut sub_config = base_config.clone();
            sub_config.enable_agent_collaboration = false;
            if let Some(p) = provider.as_deref().filter(|s| !s.trim().is_empty()) {
                sub_config.ai_provider = p.trim().to_string();
            }
            if let Some(m) = model.as_deref().filter(|s| !s.trim().is_empty()) {
                let p = sub_config.ai_provider.clone();
                sub_config.set_model_for_provider(&p, m.trim());
            }

            let allows_run_shell = permissions.allows("run_shell");
            let backend = sandbox.as_deref().unwrap_or(&base_config.sandbox_backend);
            let docker_started = if backend == "docker" && allows_run_shell {
                crate::docker_sandbox::start_session(&subagent_id, &workspace_root, &sub_config)
                    .is_ok()
            } else {
                false
            };

            // Read-only background subagents run concurrently; write-capable ones
            // serialize on the per-workspace write lane to avoid file edit collisions.
            let _write_permit = if permissions.is_write_capable() {
                crate::coop::workspace_write_semaphore(&workspace_root)
                    .acquire_owned()
                    .await
                    .ok()
            } else {
                None
            };

            let started = Instant::now();
            let subagent_id_for_progress = subagent_id.clone();
            let label_for_progress = label.clone();

            let (result, was_cancelled) = run_control::scope(&subagent_id, async {
                let mut on_progress = move |event: AgentProgress| {
                    let tagged = tag_subagent_progress(event, &label_for_progress);
                    SUBAGENT_MANAGER.record_progress(&subagent_id_for_progress, tagged);
                };
                let mut on_approve =
                    |_approval: &AgentApproval| -> Result<ApprovalOutcome, String> {
                        // Background subagents without an interactive approval channel are denied
                        // destructive actions unless read-only or pre-approved by permission rules.
                        Ok(ApprovalOutcome::Denied)
                    };
                let res = scope_permissions(
                    Some(permissions),
                    scope_system_prompt_override(
                        Some(system_prompt),
                        orchestrate_agent_loop(
                            &sub_config,
                            &current_prompt,
                            &workspace_root,
                            None,
                            None,
                            None,
                            Some(&subagent_id),
                            None,
                            None,
                            None,
                            false, // keep extended thinking enabled so live Thinking streams!
                            false,
                            &mut on_approve,
                            &mut on_progress,
                            |_| {},
                        ),
                    ),
                )
                .await;
                (res, run_control::cancelled())
            })
            .await;

            if docker_started {
                crate::docker_sandbox::stop_session(&subagent_id);
            }

            let elapsed_ms = started.elapsed().as_millis() as u64;
            let (status, reply_text) = match result {
                Ok(agent_res) => {
                    if was_cancelled {
                        (
                            AgentStatus::Cancelled,
                            "Subagent stopped by user.".to_string(),
                        )
                    } else {
                        (AgentStatus::Completed, agent_res.summary)
                    }
                }
                Err(err) => {
                    if was_cancelled {
                        (
                            AgentStatus::Cancelled,
                            "Subagent stopped by user.".to_string(),
                        )
                    } else {
                        (AgentStatus::Failed, format!("Error: {err}"))
                    }
                }
            };

            // Check if the user/parent queued a steering follow-up while we were running.
            let next_queued = if status != AgentStatus::Cancelled {
                let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(rec) = guard.get_mut(&subagent_id) {
                    if !reply_text.trim().is_empty() {
                        let msg = SubagentMessage {
                            id: format!("msg-{}", Uuid::new_v4().simple()),
                            role: "assistant".into(),
                            content: reply_text.clone(),
                            created_at_ms: now_ms(),
                            queued: false,
                        };
                        rec.messages.push(msg.clone());
                        let parent = rec.parent_chat_id.clone();
                        drop(guard);
                        self.broadcast(SubagentLiveEvent::MessageAdded {
                            parent_chat_id: parent,
                            subagent_id: subagent_id.clone(),
                            message: msg,
                        });
                        let mut guard2 = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(rec2) = guard2.get_mut(&subagent_id) {
                            // Clear queued flag on the next message and dequeue it
                            if let Some(next) = rec2.queued_messages.pop_front() {
                                for m in rec2.messages.iter_mut() {
                                    if m.queued && m.content == next {
                                        m.queued = false;
                                        break;
                                    }
                                }
                                Some(next)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else if let Some(next) = rec.queued_messages.pop_front() {
                        Some(next)
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(next_prompt) = next_queued {
                current_prompt = next_prompt;
                continue;
            }

            // Finalize session & broadcast completion notice.
            let (snapshot, steps) = {
                let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let Some(rec) = guard.get_mut(&subagent_id) else {
                    return;
                };
                rec.status = status.as_str().to_string();
                rec.elapsed_ms = rec.elapsed_ms.saturating_add(elapsed_ms);
                rec.summary_preview = summary_preview(&reply_text);
                rec.updated_at_ms = now_ms();
                rec.progress = compact_agent_progress(&rec.progress);
                // Ensure reply is recorded if not already pushed above
                let already_recorded = rec
                    .messages
                    .last()
                    .is_some_and(|m| m.role == "assistant" && m.content == reply_text);
                if !already_recorded && !reply_text.trim().is_empty() {
                    let msg = SubagentMessage {
                        id: format!("msg-{}", Uuid::new_v4().simple()),
                        role: "assistant".into(),
                        content: reply_text.clone(),
                        created_at_ms: rec.updated_at_ms,
                        queued: false,
                    };
                    rec.messages.push(msg);
                }
                (rec.snapshot(), rec.steps)
            };

            let notice = SubagentCompletionNotice {
                subagent_id: subagent_id.clone(),
                parent_chat_id: parent_chat_id.clone(),
                label,
                profile,
                status: status.as_str().to_string(),
                elapsed_ms: snapshot.elapsed_ms,
                steps,
                summary: cap_dossier(&reply_text),
            };

            if notify_parent_on_finish {
                let mut pending = self
                    .pending_completions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                pending
                    .entry(parent_chat_id.clone())
                    .or_default()
                    .push_back(notice.clone());
            }

            self.broadcast(SubagentLiveEvent::Completed {
                parent_chat_id,
                snapshot,
                notice,
            });
            break;
        }
    }
}

impl Default for SubagentManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Tags every subagent-scoped `AgentProgress` variant (tool calls, context compaction,
/// AND live thinking / extended thinking / thoughts) with the subagent's display label.
pub fn tag_subagent_progress(event: AgentProgress, label: &str) -> AgentProgress {
    match event {
        AgentProgress::ToolStart {
            action,
            input,
            call_id,
            ..
        } => AgentProgress::ToolStart {
            call_id,
            action,
            input,
            subagent: Some(label.to_string()),
        },
        AgentProgress::ToolEnd {
            elapsed_ms,
            action,
            input,
            result,
            call_id,
            status,
            ..
        } => AgentProgress::ToolEnd {
            elapsed_ms,
            call_id,
            status,
            action,
            input,
            result,
            subagent: Some(label.to_string()),
        },
        AgentProgress::ContextCompaction {
            status, message, ..
        } => AgentProgress::ContextCompaction {
            status,
            message,
            subagent: Some(label.to_string()),
        },
        AgentProgress::Thought { thought, .. } => AgentProgress::Thought {
            thought,
            subagent: Some(label.to_string()),
        },
        AgentProgress::ThinkingDelta {
            id,
            delta,
            elapsed_ms,
            ..
        } => AgentProgress::ThinkingDelta {
            id,
            delta,
            elapsed_ms,
            subagent: Some(label.to_string()),
        },
        AgentProgress::ExtendedThinking {
            id,
            thought,
            elapsed_ms,
            ..
        } => AgentProgress::ExtendedThinking {
            id,
            thought,
            elapsed_ms,
            subagent: Some(label.to_string()),
        },
        other => other,
    }
}

fn prune_old_sessions(map: &mut HashMap<String, SubagentSessionRecord>, parent_chat_id: &str) {
    let mut keys: Vec<(String, u64, bool)> = map
        .iter()
        .filter(|(_, r)| r.parent_chat_id == parent_chat_id)
        .map(|(k, r)| (k.clone(), r.created_at_ms, r.status == "running"))
        .collect();
    if keys.len() <= MAX_SESSIONS_PER_CHAT {
        return;
    }
    // Never prune running sessions; drop oldest finished sessions first.
    keys.sort_by_key(|(_, ts, running)| (*running, *ts));
    let excess = keys.len().saturating_sub(MAX_SESSIONS_PER_CHAT);
    for (id, _, running) in keys.into_iter().take(excess) {
        if !running {
            map.remove(&id);
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_subagent_progress_scopes_thinking_and_tools() {
        let delta = tag_subagent_progress(
            AgentProgress::ThinkingDelta {
                id: "t1".into(),
                delta: "checking race".into(),
                elapsed_ms: 4200,
                subagent: None,
            },
            "tracer",
        );
        assert!(matches!(
            delta,
            AgentProgress::ThinkingDelta {
                subagent: Some(ref s),
                elapsed_ms: 4200,
                ..
            } if s == "tracer"
        ));

        let ext = tag_subagent_progress(
            AgentProgress::ExtendedThinking {
                id: Some("t1".into()),
                thought: "full trace".into(),
                elapsed_ms: Some(15000),
                subagent: None,
            },
            "tracer",
        );
        assert!(matches!(
            ext,
            AgentProgress::ExtendedThinking {
                subagent: Some(ref s),
                ..
            } if s == "tracer"
        ));
    }

    #[tokio::test]
    async fn stop_cancels_only_target_subagent_without_affecting_sibling() {
        let mgr = SubagentManager::new();
        let parent = format!("chat-{}", Uuid::new_v4().simple());
        let id_a = format!("{parent}::subagent::alpha::1111");
        let id_b = format!("{parent}::subagent::beta::2222");

        mgr.register_sync_session(
            id_a.clone(),
            parent.clone(),
            "alpha".into(),
            "explorer".into(),
            "task a".into(),
            "sys".into(),
            PathBuf::from("."),
            AgentPermissions::unrestricted(),
            None,
            None,
            None,
        );
        mgr.register_sync_session(
            id_b.clone(),
            parent.clone(),
            "beta".into(),
            "explorer".into(),
            "task b".into(),
            "sys".into(),
            PathBuf::from("."),
            AgentPermissions::unrestricted(),
            None,
            None,
            None,
        );

        assert_eq!(mgr.running_count(&parent), 2);
        assert!(mgr.stop(&id_a));
        assert_eq!(mgr.running_count(&parent), 1);

        let detail_a = mgr.get(&id_a).unwrap();
        let detail_b = mgr.get(&id_b).unwrap();
        assert_eq!(detail_a.snapshot.status, "cancelled");
        assert_eq!(detail_b.snapshot.status, "running");
    }

    #[test]
    fn send_message_queues_steering_prompt_while_running() {
        let mgr = SubagentManager::new();
        let parent = format!("chat-{}", Uuid::new_v4().simple());
        let id = format!("{parent}::subagent::scout::9999");

        mgr.register_sync_session(
            id.clone(),
            parent.clone(),
            "scout".into(),
            "explorer".into(),
            "inspect api".into(),
            "sys".into(),
            PathBuf::from("."),
            AgentPermissions::unrestricted(),
            None,
            None,
            None,
        );

        let snap = mgr
            .send_message(
                &id,
                "user",
                "Also check auth middleware",
                &MintConfig::default(),
            )
            .expect("queue message");
        assert_eq!(snap.queued_count, 1);
        let detail = mgr.get(&id).unwrap();
        assert_eq!(detail.queued_messages, vec!["Also check auth middleware"]);
        assert!(detail.messages.last().unwrap().queued);
    }
}
