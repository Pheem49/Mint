//! Serializable domain types and streaming event envelopes for Co-op.

use serde::{Deserialize, Serialize};

use crate::orchestration::{AgentApproval, AgentProgress};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoopRoomKind {
    Channel,
    Dm,
}

impl CoopRoomKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Channel => "channel",
            Self::Dm => "dm",
        }
    }

    pub fn parse(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("dm") {
            Self::Dm
        } else {
            Self::Channel
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoopRoutingMode {
    Lead,
    Broadcast,
}

impl CoopRoutingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Broadcast => "broadcast",
        }
    }

    pub fn parse(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("broadcast") {
            Self::Broadcast
        } else {
            Self::Lead
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoopSenderKind {
    User,
    Agent,
    System,
}

impl CoopSenderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
            Self::System => "system",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "agent" => Self::Agent,
            "system" => Self::System,
            _ => Self::User,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoopRunStatus {
    Queued,
    Running,
    Streaming,
    Completed,
    Failed,
    Cancelled,
}

impl CoopRunStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Streaming => "streaming",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "streaming" => Self::Streaming,
            "failed" => Self::Failed,
            "cancelled" | "canceled" => Self::Cancelled,
            _ => Self::Completed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CoopAgent {
    pub id: String,
    pub handle: String,
    pub name: String,
    pub role: String,
    pub color: String,
    pub avatar: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub system_prompt: String,
    /// `None` means full agentic tool access (minus recursive subagent dispatch).
    pub tools: Option<Vec<String>>,
    pub source_subagent: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CoopAgentDraft {
    pub id: Option<String>,
    pub handle: String,
    pub name: String,
    pub role: String,
    pub color: Option<String>,
    pub avatar: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub system_prompt: String,
    pub tools: Option<Vec<String>>,
    pub source_subagent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CoopRoom {
    pub id: String,
    pub kind: CoopRoomKind,
    pub name: String,
    pub topic: String,
    pub workspace_path: Option<String>,
    pub routing_mode: CoopRoutingMode,
    pub lead_agent_id: Option<String>,
    pub member_agent_ids: Vec<String>,
    /// Reserved for Phase 2 folder grouping.
    pub folder_name: Option<String>,
    /// Reserved for Phase 2 unread tracking.
    pub last_read_at: Option<String>,
    pub last_message_preview: Option<String>,
    pub last_message_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CoopRoomDraft {
    pub id: Option<String>,
    pub name: String,
    pub topic: Option<String>,
    pub workspace_path: Option<String>,
    pub routing_mode: Option<CoopRoutingMode>,
    pub lead_agent_id: Option<String>,
    pub member_agent_ids: Vec<String>,
    pub folder_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CoopDelegationTask {
    pub id: String,
    pub run_id: String,
    pub agent_id: String,
    pub agent_handle: String,
    pub agent_name: String,
    pub instruction: String,
    pub status: CoopRunStatus,
    pub summary: Option<String>,
    pub elapsed_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CoopSession {
    pub id: String,
    pub room_id: String,
    pub title: String,
    pub message_count: usize,
    pub last_message_preview: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CoopMessage {
    pub id: i64,
    pub room_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub sender_kind: CoopSenderKind,
    pub agent_id: Option<String>,
    pub agent_handle: Option<String>,
    pub agent_name: Option<String>,
    pub agent_role: Option<String>,
    pub agent_color: Option<String>,
    pub agent_avatar: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub content: String,
    pub status: CoopRunStatus,
    pub agent_activity_json: Option<String>,
    pub delegations: Vec<CoopDelegationTask>,
    pub parent_message_id: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoopTurnRequest {
    pub room_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    pub prompt: String,
    pub workspace_path: Option<String>,
    pub user_name: Option<String>,
    #[serde(default)]
    pub fast_mode: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum CoopEvent {
    RunStarted {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "sessionTitle")]
        session_title: String,
        mode: String,
        #[serde(rename = "userMessage")]
        user_message: CoopMessage,
    },
    DelegationPlanned {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        #[serde(rename = "leadAgentId")]
        lead_agent_id: Option<String>,
        tasks: Vec<CoopDelegationTask>,
    },
    DelegationUpdated {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        task: CoopDelegationTask,
    },
    AgentStarted {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        message: CoopMessage,
        #[serde(rename = "taskId")]
        task_id: Option<String>,
    },
    AgentChunk {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        #[serde(rename = "messageId")]
        message_id: i64,
        #[serde(rename = "agentId")]
        agent_id: String,
        delta: String,
    },
    AgentProgress {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        #[serde(rename = "messageId")]
        message_id: i64,
        #[serde(rename = "agentId")]
        agent_id: String,
        progress: AgentProgress,
    },
    ApprovalRequested {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        #[serde(rename = "agentId")]
        agent_id: String,
        #[serde(rename = "agentName")]
        agent_name: String,
        token: String,
        approval: AgentApproval,
        /// What "don't ask again" would cover, when that is possible.
        #[serde(default)]
        remember: Option<crate::approval_policy::Remember>,
        /// Why it is not possible.
        #[serde(default, rename = "askReason")]
        ask_reason: Option<String>,
    },
    AgentFinished {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        message: CoopMessage,
        #[serde(rename = "elapsedMs")]
        elapsed_ms: u64,
        error: Option<String>,
    },
    RunFinished {
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "roomId")]
        room_id: String,
        status: CoopRunStatus,
        #[serde(rename = "completedAgents")]
        completed_agents: usize,
        #[serde(rename = "failedAgents")]
        failed_agents: usize,
    },
    Error {
        #[serde(rename = "runId")]
        run_id: Option<String>,
        #[serde(rename = "roomId")]
        room_id: String,
        message: String,
    },
}
