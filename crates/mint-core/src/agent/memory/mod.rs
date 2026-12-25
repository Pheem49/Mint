use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

mod background_tasks;
mod facts_skills;
mod interactions;
mod schema;
mod sessions;
mod sources;
#[cfg(test)]
mod tests;
mod usage;

pub use background_tasks::{BackgroundTaskRecord, BackgroundTaskStatus};

pub use interactions::normalize_sqlite_utc_timestamp;
use sessions::normalized_chat_id;
pub use sessions::{
    CliBridgeSessionKey, generate_cli_session_id, is_cli_chat_id, scoped_chat_id, subagent_name,
};
pub use sources::{ConversationSources, SessionAttachment, SourceAttachment};
pub use usage::{
    DailyProviderSlice, DailyUsageBucket, ModelUsageBreakdown, ProviderUsageBreakdown,
    UsageAnalyticsReport, UsageEventInput, UsageTotals, estimate_cost_usd,
};

pub const CHAT_CLI_ID: &str = "cli";
pub const DEFAULT_CONVERSATION_ID: &str = "conversation-default";

#[derive(Debug, Error)]
pub enum MemoryError {
    #[error("library error: {0}")]
    Library(String),
    #[error("co-op error: {0}")]
    Coop(String),
    #[error("trajectory error: {0}")]
    Trajectory(String),
    #[error("unable to determine the user config directory")]
    ConfigDirectoryUnavailable,
    #[error("unable to create database directory {path}: {source}")]
    CreateDirectory {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
}

#[derive(Debug, Clone)]
pub struct MemoryStore {
    path: PathBuf,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InteractionMemory {
    pub id: i64,
    pub chat_id: String,
    pub user_text: String,
    pub ai_text: String,
    pub provider: String,
    pub model: String,
    pub fallback_provider: Option<String>,
    pub created_at: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_activity: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationChange {
    pub sequence: i64,
    pub interaction_id: i64,
    pub interaction: Option<InteractionMemory>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationChanges {
    pub changes: Vec<ConversationChange>,
    pub cursor: i64,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationSnapshot {
    pub interactions: Vec<InteractionMemory>,
    pub cursor: i64,
    pub has_older: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_language: Option<String>,
    #[serde(default)]
    pub message_count: usize,
    #[serde(default)]
    pub total_bytes: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LearnedSkill {
    pub id: i64,
    pub name: String,
    pub source_path: String,
    pub content: String,
    pub created_at: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default, rename = "is_workspace")]
    pub is_workspace: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub id: i64,
    /// `"user"` / `"preference"` are always injected; `"project"` only when the
    /// active workspace matches `project_path`.
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_path: Option<String>,
    pub body: String,
    /// The subagent that produced this fact, if any. `None` = shared / directly
    /// user-authored, injected into every agent's context. `Some(name)` =
    /// quarantined: only injected when that same subagent runs again, until it
    /// is promoted (see [`MemoryStore::promote_fact`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSession {
    pub workspace_path: String,
    pub summary: String,
    pub verification: String,
    pub updated_at: String,
}

impl MemoryStore {
    pub fn open_default() -> Result<Self, MemoryError> {
        Ok(Self::open(memory_path()?))
    }

    pub fn open(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub(crate) fn connection(&self) -> Result<Connection, MemoryError> {
        if let Some(directory) = self.path.parent() {
            std::fs::create_dir_all(directory).map_err(|source| MemoryError::CreateDirectory {
                path: directory.to_path_buf(),
                source,
            })?;
        }
        let connection = Connection::open(&self.path)?;
        // journal_mode=WAL (set in `initialize` below) means readers never
        // block writers, but two concurrent writers — always possible with
        // multiple Mint surfaces sharing this DB, more so now that
        // `live_sync` polls it continuously — still serialize against each
        // other. Without a busy_timeout the losing writer fails immediately
        // with SQLITE_BUSY instead of waiting briefly for the lock.
        connection.busy_timeout(std::time::Duration::from_millis(5000))?;

        static INITIALIZED_DATABASES: std::sync::LazyLock<
            std::sync::Mutex<std::collections::HashSet<PathBuf>>,
        > = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashSet::new()));

        // Publish readiness only after initialization succeeds. Companion and API
        // reads may open the same database concurrently during startup.
        let mut initialized = INITIALIZED_DATABASES
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !initialized.contains(&self.path) {
            schema::initialize(
                &connection,
                memory_path().is_ok_and(|default_path| default_path == self.path),
            )?;
            // OAuth tokens live beside chat history; restrict the file once per
            // path per process, including databases created by older versions.
            restrict_to_owner(&self.path);
            initialized.insert(self.path.clone());
        }
        drop(initialized);
        Ok(connection)
    }
}

#[cfg(unix)]
fn restrict_to_owner(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) {}

pub fn memory_path() -> Result<PathBuf, MemoryError> {
    crate::mint_config_dir()
        .map(|directory| directory.join("mint-knowledge.sqlite"))
        .ok_or(MemoryError::ConfigDirectoryUnavailable)
}
