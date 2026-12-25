use rusqlite::{OptionalExtension, params};

use super::interactions::normalize_sqlite_utc_timestamp;
use super::schema::{ensure_builtin_chat_sessions, ensure_chat_session_row};
use super::{
    CHAT_CLI_ID, ChatSession, DEFAULT_CONVERSATION_ID, InteractionMemory, MemoryError, MemoryStore,
    WorkspaceSession,
};

/// Disabled: previously scoped the shared "cli" conversation by workspace,
/// but "workspace" in this app is a UI selection the user switches often
/// (the Workspace picker), not a stable per-process identity like a
/// terminal's cwd — scoping on it fragmented the one conversation meant to
/// stay shared across the CLI, desktop, and web into a different bucket
/// every time the selected workspace changed, making history disappear.
/// Always returns `chat_id` unchanged now; kept as a passthrough (rather
/// than removing it and its call sites) so this can be revisited later
/// with a stabler workspace identity.
pub fn scoped_chat_id(chat_id: &str, _workspace_path: Option<&str>) -> String {
    chat_id.to_owned()
}

/// True for the unscoped `"cli"` id or any workspace-scoped variant of it
/// (`"cli::<hash>"`), but NOT a subagent id nested under one
/// (`"cli::subagent::<name>"`, or `"cli::<hash>::subagent::<name>"`) —
/// those must keep behaving like a normal, deletable conversation exactly
/// as they do today, unaffected by workspace scoping.
pub fn is_cli_chat_id(chat_id: &str) -> bool {
    chat_id == CHAT_CLI_ID
        || (chat_id.starts_with(&format!("{CHAT_CLI_ID}::")) && !chat_id.contains("::subagent::"))
}

pub fn generate_cli_session_id() -> String {
    let raw_uuid = uuid::Uuid::new_v4().to_string();
    let short_id = &raw_uuid.replace('-', "")[..12];
    format!("cli::{short_id}")
}

/// The subagent name embedded in a chat id of the form
/// `"<parent>::subagent::<name>"` (see `dispatch_one_subagent`), or `None` for
/// an ordinary conversation. Used to scope which agent a fact belongs to and
/// which facts an agent sees.
pub fn subagent_name(chat_id: &str) -> Option<&str> {
    chat_id
        .rsplit_once("::subagent::")
        .map(|(_, name)| name)
        .filter(|name| !name.is_empty())
}

impl MemoryStore {
    pub fn list_chat_sessions(&self) -> Result<Vec<ChatSession>, MemoryError> {
        let connection = self.connection()?;
        ensure_builtin_chat_sessions(&connection)?;
        let _ = connection.execute(
            "DELETE FROM chat_sessions
             WHERE id != ?1
               AND id != ?2
               AND kind = 'conversation'
               AND id NOT LIKE 'cron::%'
               AND id NOT LIKE 'coop::%'
               AND (SELECT COUNT(*) FROM interaction_memories WHERE interaction_memories.chat_id = chat_sessions.id) = 0",
            params![DEFAULT_CONVERSATION_ID, CHAT_CLI_ID],
        );
        let mut statement = connection.prepare(
            "SELECT s.id, s.title, s.kind, s.created_at, s.updated_at,
                    s.workspace_path, s.git_branch, s.main_language,
                    COUNT(m.id) AS msg_count,
                    COALESCE(SUM(LENGTH(m.user_text) + LENGTH(m.ai_text)), 0) AS total_bytes
             FROM chat_sessions s
             LEFT JOIN interaction_memories m ON m.chat_id = s.id
             WHERE s.id NOT LIKE 'coop::%'
             GROUP BY s.id
             ORDER BY CASE WHEN s.id = ?1 THEN 0 ELSE 1 END, s.updated_at DESC",
        )?;
        let rows = statement.query_map(params![CHAT_CLI_ID], |row| {
            let created_raw: String = row.get(3)?;
            let updated_raw: String = row.get(4)?;
            let msg_count: i64 = row.get(8)?;
            let bytes: i64 = row.get(9)?;
            Ok(ChatSession {
                id: row.get(0)?,
                title: row.get(1)?,
                kind: row.get(2)?,
                created_at: normalize_sqlite_utc_timestamp(&created_raw),
                updated_at: normalize_sqlite_utc_timestamp(&updated_raw),
                workspace_path: row.get(5)?,
                git_branch: row.get(6)?,
                main_language: row.get(7)?,
                message_count: msg_count.max(0) as usize,
                total_bytes: bytes.max(0) as usize,
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn update_chat_session_metadata(
        &self,
        chat_id: &str,
        workspace_path: Option<&str>,
        git_branch: Option<&str>,
        main_language: Option<&str>,
    ) -> Result<(), MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        ensure_builtin_chat_sessions(&connection)?;
        ensure_chat_session_row(&connection, &chat_id)?;
        connection.execute(
            "UPDATE chat_sessions
             SET workspace_path = COALESCE(?2, workspace_path),
                 git_branch = COALESCE(?3, git_branch),
                 main_language = COALESCE(?4, main_language),
                 updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1",
            params![chat_id, workspace_path, git_branch, main_language],
        )?;
        Ok(())
    }

    pub fn set_chat_session_workspace(
        &self,
        chat_id: &str,
        workspace_path: Option<&str>,
    ) -> Result<(), MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        ensure_builtin_chat_sessions(&connection)?;
        ensure_chat_session_row(&connection, &chat_id)?;
        connection.execute(
            "UPDATE chat_sessions
             SET workspace_path = ?2,
                 updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1",
            params![chat_id, workspace_path],
        )?;
        Ok(())
    }

    pub fn create_cli_session(
        &self,
        workspace_path: Option<&str>,
        git_branch: Option<&str>,
        main_language: Option<&str>,
    ) -> Result<String, MemoryError> {
        let session_id = generate_cli_session_id();
        self.register_cli_session(&session_id, workspace_path, git_branch, main_language)?;
        Ok(session_id)
    }

    pub fn register_cli_session(
        &self,
        session_id: &str,
        workspace_path: Option<&str>,
        git_branch: Option<&str>,
        main_language: Option<&str>,
    ) -> Result<(), MemoryError> {
        let connection = self.connection()?;
        ensure_builtin_chat_sessions(&connection)?;
        connection.execute(
            "INSERT OR IGNORE INTO chat_sessions (id, title, kind, workspace_path, git_branch, main_language)
             VALUES (?1, 'New chat', 'cli', ?2, ?3, ?4)",
            params![session_id, workspace_path, git_branch, main_language],
        )?;
        Ok(())
    }

    pub fn get_session_preview(
        &self,
        chat_id: &str,
        limit: usize,
    ) -> Result<Vec<InteractionMemory>, MemoryError> {
        self.recent_interactions_for_chat(chat_id, limit)
    }

    /// Registers a chat session with an explicit title/kind up front instead
    /// of the "New chat" placeholder — used to give a scheduled task's
    /// conversation its task name immediately (visible in the sidebar even
    /// before it has run once), rather than waiting for the generic
    /// first-message-based rename in `add_interaction_for_chat_with_fallback`
    /// to kick in. A no-op if the session already exists.
    pub fn ensure_named_chat_session(
        &self,
        chat_id: &str,
        title: &str,
        kind: &str,
    ) -> Result<(), MemoryError> {
        let connection = self.connection()?;
        connection.execute(
            "INSERT OR IGNORE INTO chat_sessions (id, title, kind)
             VALUES (?1, ?2, ?3)",
            params![chat_id, title, kind],
        )?;
        Ok(())
    }

    pub fn delete_chat_session(&self, chat_id: &str) -> Result<usize, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        if chat_id == CHAT_CLI_ID {
            return Ok(0);
        }
        let connection = self.connection()?;
        let transaction = connection.unchecked_transaction()?;
        transaction.execute(
            "DELETE FROM library_references WHERE chat_id = ?1",
            params![chat_id],
        )?;
        transaction.execute(
            "DELETE FROM session_skill_reads WHERE chat_id = ?1",
            params![chat_id],
        )?;
        transaction.execute(
            "DELETE FROM interaction_memories WHERE chat_id = ?1",
            params![chat_id],
        )?;
        delete_cli_bridge_sessions_on_conn(&transaction, &chat_id)?;
        // No `kind` filter here: the `is_cli_chat_id` guard above is what
        // protects the cli session(s) that must never be deleted this way.
        // Restricting to `kind = 'conversation'` used to also block deleting
        // any other kind (e.g. a stale row left behind by a since-removed
        // feature) even though nothing else needs that protection.
        let deleted =
            transaction.execute("DELETE FROM chat_sessions WHERE id = ?1", params![chat_id])?;
        transaction.commit()?;
        crate::chat::clear_cli_session_for_chat(&chat_id);
        if let Err(error) = crate::mcp_result::delete_chat_artifacts(&chat_id) {
            crate::log_background_warning(format!(
                "Could not remove conversation artifacts: {error}"
            ));
        }
        Ok(deleted)
    }

    /// Deletes `chat_id`'s conversation only if it has no interactions yet.
    ///
    /// Used when a scheduled task is removed: `CronStore::add` eagerly
    /// creates its conversation up front (titled, so it appears in the
    /// sidebar immediately instead of waiting for a first run) via
    /// `ensure_named_chat_session`, but if the task is deleted — or an "edit"
    /// is implemented as delete-then-recreate — before it ever actually
    /// fires, that placeholder conversation has zero interactions and would
    /// otherwise sit in the sidebar forever with nothing in it. A task that
    /// *did* run keeps its history: this only clears the empty case.
    pub fn delete_chat_session_if_empty(&self, chat_id: &str) -> Result<bool, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        if is_cli_chat_id(&chat_id) {
            return Ok(false);
        }
        let connection = self.connection()?;
        let transaction = connection.unchecked_transaction()?;
        let count: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM interaction_memories WHERE chat_id = ?1",
            params![chat_id],
            |row| row.get(0),
        )?;
        if count > 0 {
            return Ok(false);
        }
        let deleted = transaction.execute(
            "DELETE FROM chat_sessions
             WHERE id = ?1 AND kind = 'conversation'",
            params![chat_id],
        )?;
        transaction.commit()?;
        Ok(deleted > 0)
    }

    pub fn rename_chat_session(
        &self,
        chat_id: &str,
        new_title: &str,
    ) -> Result<usize, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        let updated = connection.execute(
            "UPDATE chat_sessions
             SET title = ?2,
                 updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1",
            params![chat_id, new_title.trim()],
        )?;
        Ok(updated)
    }

    pub fn save_workspace_session(
        &self,
        workspace_path: &str,
        summary: &str,
        verification: &str,
    ) -> Result<(), MemoryError> {
        let connection = self.connection()?;
        connection.execute(
            "INSERT INTO workspace_sessions (workspace_path, summary, verification, updated_at)
             VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP)
             ON CONFLICT(workspace_path) DO UPDATE SET
               summary = excluded.summary,
               verification = excluded.verification,
               updated_at = CURRENT_TIMESTAMP",
            params![workspace_path, summary, verification],
        )?;
        Ok(())
    }

    pub fn workspace_session(
        &self,
        workspace_path: &str,
    ) -> Result<Option<WorkspaceSession>, MemoryError> {
        let connection = self.connection()?;
        Ok(connection
            .query_row(
                "SELECT workspace_path, summary, verification, updated_at
                 FROM workspace_sessions WHERE workspace_path = ?1",
                params![workspace_path],
                |row| {
                    Ok(WorkspaceSession {
                        workspace_path: row.get(0)?,
                        summary: row.get(1)?,
                        verification: row.get(2)?,
                        updated_at: row.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn get_cli_bridge_session(
        &self,
        key: &CliBridgeSessionKey,
    ) -> Result<Option<String>, MemoryError> {
        let connection = self.connection()?;
        Ok(connection
            .query_row(
                "SELECT session_id FROM cli_bridge_sessions
                 WHERE provider = ?1 AND binary = ?2 AND model = ?3
                   AND workspace = ?4 AND read_only = ?5 AND chat_id = ?6",
                params![
                    key.provider,
                    key.binary,
                    key.model,
                    key.workspace,
                    i64::from(key.read_only),
                    key.chat_id,
                ],
                |row| row.get::<_, String>(0),
            )
            .optional()?)
    }

    pub fn upsert_cli_bridge_session(
        &self,
        key: &CliBridgeSessionKey,
        session_id: &str,
    ) -> Result<(), MemoryError> {
        let sid = session_id.trim();
        if sid.is_empty() {
            return Ok(());
        }
        let connection = self.connection()?;
        connection.execute(
            "INSERT INTO cli_bridge_sessions
               (provider, binary, model, workspace, read_only, chat_id, session_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, CURRENT_TIMESTAMP)
             ON CONFLICT(provider, binary, model, workspace, read_only, chat_id) DO UPDATE SET
               synced_interaction_id = CASE WHEN session_id = excluded.session_id
                 THEN synced_interaction_id END,
               session_id = excluded.session_id,
               updated_at = CURRENT_TIMESTAMP",
            params![
                key.provider,
                key.binary,
                key.model,
                key.workspace,
                i64::from(key.read_only),
                key.chat_id,
                sid,
            ],
        )?;
        Ok(())
    }

    /// Records that the session has seen the conversation up to the turn now
    /// running, or up to the last completed one between turns.
    pub fn mark_cli_bridge_session_synced(
        &self,
        key: &CliBridgeSessionKey,
    ) -> Result<(), MemoryError> {
        let connection = self.connection()?;
        connection.execute(
            "UPDATE cli_bridge_sessions SET synced_interaction_id = (
               SELECT COALESCE(
                 MAX(CASE WHEN status = 'running' THEN id END),
                 MAX(CASE WHEN status = 'completed' THEN id END),
                 0)
               FROM interaction_memories WHERE chat_id = ?7)
             WHERE provider = ?1 AND binary = ?2 AND model = ?3
               AND workspace = ?4 AND read_only = ?5 AND chat_id = ?6",
            params![
                key.provider,
                key.binary,
                key.model,
                key.workspace,
                i64::from(key.read_only),
                key.chat_id,
                normalized_chat_id(&key.chat_id),
            ],
        )?;
        Ok(())
    }

    /// Completed `(user, assistant)` turns the session has not seen, oldest
    /// first, keeping the newest `limit`. Empty when that is not known.
    pub fn turns_missed_by_cli_bridge_session(
        &self,
        key: &CliBridgeSessionKey,
        limit: usize,
    ) -> Result<Vec<(String, String)>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT user_text, ai_text FROM interaction_memories
             WHERE chat_id = ?7 AND status = 'completed' AND id > (
               SELECT synced_interaction_id FROM cli_bridge_sessions
               WHERE provider = ?1 AND binary = ?2 AND model = ?3
                 AND workspace = ?4 AND read_only = ?5 AND chat_id = ?6)
             ORDER BY id DESC LIMIT ?8",
        )?;
        let rows = statement.query_map(
            params![
                key.provider,
                key.binary,
                key.model,
                key.workspace,
                i64::from(key.read_only),
                key.chat_id,
                normalized_chat_id(&key.chat_id),
                limit as i64,
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let mut turns = rows.collect::<Result<Vec<_>, _>>()?;
        turns.reverse();
        Ok(turns)
    }

    pub fn delete_cli_bridge_session(
        &self,
        key: &CliBridgeSessionKey,
    ) -> Result<usize, MemoryError> {
        let connection = self.connection()?;
        Ok(connection.execute(
            "DELETE FROM cli_bridge_sessions
             WHERE provider = ?1 AND binary = ?2 AND model = ?3
               AND workspace = ?4 AND read_only = ?5 AND chat_id = ?6",
            params![
                key.provider,
                key.binary,
                key.model,
                key.workspace,
                i64::from(key.read_only),
                key.chat_id,
            ],
        )?)
    }

    pub fn delete_cli_bridge_sessions_for_chat(&self, chat_id: &str) -> Result<usize, MemoryError> {
        let connection = self.connection()?;
        delete_cli_bridge_sessions_on_conn(&connection, chat_id)
    }
}

pub(super) fn delete_cli_bridge_sessions_on_conn(
    connection: &rusqlite::Connection,
    chat_id: &str,
) -> Result<usize, MemoryError> {
    let trimmed = chat_id.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    let escaped = trimmed
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let suffix = format!("%::{escaped}");
    Ok(connection.execute(
        "DELETE FROM cli_bridge_sessions WHERE chat_id = ?1 OR chat_id LIKE ?2 ESCAPE '\\'",
        params![trimmed, suffix],
    )?)
}

/// Scoped persistence key for external CLI session resume (`agy --resume`,
/// `opencode --session`, `claude --resume`, `codex exec resume`), ensuring
/// model, thinking effort, workspace, or Plan Mode changes never resume a
/// mismatched CLI conversation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CliBridgeSessionKey {
    pub provider: String,
    pub binary: String,
    pub model: String,
    pub workspace: String,
    pub read_only: bool,
    pub chat_id: String,
}

pub(super) fn normalized_chat_id(chat_id: &str) -> String {
    let trimmed = chat_id.trim();
    if trimmed.is_empty() || trimmed == "default" {
        DEFAULT_CONVERSATION_ID.to_owned()
    } else {
        trimmed.to_owned()
    }
}
