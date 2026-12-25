use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::facts_skills::fts_match_query;
use super::schema::{ensure_builtin_chat_sessions, ensure_chat_session_row};
use super::sessions::normalized_chat_id;
use super::{
    ConversationChange, ConversationChanges, ConversationSnapshot, DEFAULT_CONVERSATION_ID,
    InteractionMemory, MemoryError, MemoryStore,
};

impl MemoryStore {
    pub fn set_profile(&self, key: &str, value: &str) -> Result<(), MemoryError> {
        let connection = self.connection()?;
        connection.execute(
            "INSERT INTO user_profile (key, value, updated_at)
             VALUES (?1, ?2, CURRENT_TIMESTAMP)
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               updated_at = CURRENT_TIMESTAMP",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_profile(&self, key: &str) -> Result<Option<String>, MemoryError> {
        let connection = self.connection()?;
        Ok(connection
            .query_row(
                "SELECT value FROM user_profile WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn add_interaction(&self, user_text: &str, ai_text: &str) -> Result<i64, MemoryError> {
        self.add_interaction_with_metadata(user_text, ai_text, "", "")
    }

    pub fn add_interaction_with_metadata(
        &self,
        user_text: &str,
        ai_text: &str,
        provider: &str,
        model: &str,
    ) -> Result<i64, MemoryError> {
        self.add_interaction_for_chat(DEFAULT_CONVERSATION_ID, user_text, ai_text, provider, model)
    }

    pub fn add_interaction_for_chat(
        &self,
        chat_id: &str,
        user_text: &str,
        ai_text: &str,
        provider: &str,
        model: &str,
    ) -> Result<i64, MemoryError> {
        self.add_interaction_for_chat_with_fallback(
            chat_id, user_text, ai_text, provider, model, None,
        )
    }

    pub fn add_interaction_for_chat_with_fallback(
        &self,
        chat_id: &str,
        user_text: &str,
        ai_text: &str,
        provider: &str,
        model: &str,
        fallback_provider: Option<&str>,
    ) -> Result<i64, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        ensure_builtin_chat_sessions(&connection)?;
        ensure_chat_session_row(&connection, &chat_id)?;
        connection.execute(
            "INSERT INTO interaction_memories (chat_id, user_text, ai_text, provider, model, fallback_provider)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![chat_id, user_text, ai_text, provider, model, fallback_provider],
        )?;
        connection.execute(
            "UPDATE chat_sessions
             SET title = CASE
               WHEN title = 'New chat' AND ?2 != '' THEN substr(?2, 1, 80)
               ELSE title
             END,
             updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1",
            params![chat_id, user_text.trim()],
        )?;
        Ok(connection.last_insert_rowid())
    }

    /// Insert a visible prompt before any provider or tool work begins.
    pub fn start_turn(&self, chat_id: &str, user_text: &str) -> Result<i64, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure_chat_session_row(&tx, &chat_id)?;
        tx.execute(
            "INSERT INTO interaction_memories (chat_id, user_text, ai_text, status, lease_until)
             VALUES (?1, ?2, '', 'queued', unixepoch() + 45)",
            params![chat_id, user_text],
        )?;
        let id = tx.last_insert_rowid();
        tx.execute(
            "UPDATE chat_sessions SET title = CASE
               WHEN title = 'New chat' AND trim(?2) != '' THEN substr(trim(?2), 1, 80)
               ELSE title END, updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
            params![chat_id, user_text],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Claim only the oldest unfinished turn. The short transaction never spans AI work.
    pub fn claim_turn(&self, chat_id: &str, id: i64) -> Result<bool, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE interaction_memories SET status = 'interrupted', lease_until = 0
             WHERE chat_id = ?1 AND status IN ('queued', 'running') AND lease_until < unixepoch()",
            params![chat_id],
        )?;
        let own_status: Option<String> = tx
            .query_row(
                "SELECT status FROM interaction_memories WHERE id = ?1 AND chat_id = ?2",
                params![id, chat_id],
                |row| row.get(0),
            )
            .optional()?;
        if own_status.as_deref() != Some("queued") {
            tx.commit()?;
            return Err(MemoryError::Database(rusqlite::Error::QueryReturnedNoRows));
        }
        let earlier: i64 = tx.query_row(
            "SELECT count(*) FROM interaction_memories
             WHERE chat_id = ?1 AND id < ?2 AND status IN ('queued', 'running')",
            params![chat_id, id],
            |row| row.get(0),
        )?;
        let claimed = if earlier == 0 {
            tx.execute(
                "UPDATE interaction_memories SET status = 'running', lease_until = unixepoch() + 45
                 WHERE id = ?1 AND chat_id = ?2 AND status = 'queued'",
                params![id, chat_id],
            )? == 1
        } else {
            false
        };
        tx.commit()?;
        Ok(claimed)
    }

    pub fn renew_turn(&self, id: i64) -> Result<(), MemoryError> {
        self.connection()?.execute(
            "UPDATE interaction_memories SET lease_until = unixepoch() + 45
             WHERE id = ?1 AND status IN ('queued', 'running')",
            params![id],
        )?;
        Ok(())
    }

    fn expire_abandoned_turns(connection: &Connection, chat_id: &str) -> Result<(), MemoryError> {
        connection.execute(
            "UPDATE interaction_memories SET status = 'interrupted', lease_until = 0
             WHERE chat_id = ?1 AND status IN ('queued', 'running') AND lease_until < unixepoch()",
            params![normalized_chat_id(chat_id)],
        )?;
        Ok(())
    }

    pub fn finish_turn(
        &self,
        id: i64,
        ai_text: &str,
        provider: &str,
        model: &str,
        fallback_provider: Option<&str>,
    ) -> Result<(), MemoryError> {
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE interaction_memories SET ai_text = ?2, provider = ?3, model = ?4,
             fallback_provider = ?5, status = 'completed', lease_until = 0
             WHERE id = ?1 AND status = 'running'",
            params![id, ai_text, provider, model, fallback_provider],
        )?;
        if changed != 1 {
            return Err(MemoryError::Database(rusqlite::Error::QueryReturnedNoRows));
        }
        Ok(())
    }

    pub fn end_turn(&self, id: i64, status: &str) -> Result<(), MemoryError> {
        self.end_turn_with_reason(id, status, None)
    }

    pub fn end_turn_with_reason(
        &self,
        id: i64,
        status: &str,
        reason: Option<&str>,
    ) -> Result<(), MemoryError> {
        if !matches!(status, "failed" | "interrupted") {
            return Ok(());
        }
        let trimmed_reason = reason.map(str::trim).filter(|s| !s.is_empty());
        if let Some(reason_text) = trimmed_reason {
            self.connection()?.execute(
                "UPDATE interaction_memories SET status = ?2, ai_text = ?3, lease_until = 0
                 WHERE id = ?1 AND status IN ('queued', 'running')",
                params![id, status, reason_text],
            )?;
        } else {
            self.connection()?.execute(
                "UPDATE interaction_memories SET status = ?2, lease_until = 0
                 WHERE id = ?1 AND status IN ('queued', 'running')",
                params![id, status],
            )?;
        }
        Ok(())
    }

    /// Rows changed after `after`, each once at its latest sequence: a running
    /// turn saves its activity every second, and every change carries the row.
    pub fn conversation_changes(
        &self,
        chat_id: &str,
        after: i64,
        limit: usize,
    ) -> Result<ConversationChanges, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        Self::expire_abandoned_turns(&connection, &chat_id)?;
        let mut statement = connection.prepare(
            "SELECT c.sequence, c.interaction_id,
                    m.id, m.chat_id, m.user_text, m.ai_text, m.provider, m.model,
                    m.fallback_provider, m.created_at, m.agent_activity_json, m.status
             FROM (SELECT max(sequence) AS sequence, interaction_id
                   FROM conversation_changes
                   WHERE chat_id = ?1 AND sequence > ?2
                   GROUP BY interaction_id) c
             LEFT JOIN interaction_memories m ON m.id = c.interaction_id AND m.chat_id = ?1
             ORDER BY c.sequence LIMIT ?3",
        )?;
        let rows = statement.query_map(
            params![chat_id, after, limit.clamp(1, 200) as i64 + 1],
            |row| {
                let sequence: i64 = row.get(0)?;
                let interaction_id: i64 = row.get(1)?;
                let interaction = if row.get::<_, Option<i64>>(2)?.is_some() {
                    let agent_activity = row
                        .get::<_, Option<String>>(10)?
                        .and_then(|raw| serde_json::from_str(&raw).ok());
                    let created: String = row.get(9)?;
                    Some(InteractionMemory {
                        id: row.get(2)?,
                        chat_id: row.get(3)?,
                        user_text: row.get(4)?,
                        ai_text: row.get(5)?,
                        provider: row.get(6)?,
                        model: row.get(7)?,
                        fallback_provider: row.get(8)?,
                        created_at: normalize_sqlite_utc_timestamp(&created),
                        agent_activity,
                        status: row.get(11)?,
                    })
                } else {
                    None
                };
                Ok(ConversationChange {
                    sequence,
                    interaction_id,
                    interaction,
                })
            },
        )?;
        let mut changes = rows.collect::<Result<Vec<_>, _>>()?;
        let has_more = changes.len() > limit.clamp(1, 200);
        if has_more {
            changes.pop();
        }
        let cursor = changes.last().map_or(after, |change| change.sequence);
        Ok(ConversationChanges {
            changes,
            cursor,
            has_more,
        })
    }

    pub fn latest_conversation_sequence(&self, chat_id: &str) -> Result<i64, MemoryError> {
        let connection = self.connection()?;
        Self::expire_abandoned_turns(&connection, chat_id)?;
        Ok(connection.query_row(
            "SELECT coalesce(max(sequence), 0) FROM conversation_changes WHERE chat_id = ?1",
            params![normalized_chat_id(chat_id)],
            |row| row.get(0),
        )?)
    }

    pub fn conversation_snapshot(
        &self,
        chat_id: &str,
        before_id: Option<i64>,
        limit: usize,
    ) -> Result<ConversationSnapshot, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let mut connection = self.connection()?;
        Self::expire_abandoned_turns(&connection, &chat_id)?;
        let tx = connection.transaction()?;
        let cursor: i64 = tx.query_row(
            "SELECT coalesce(max(sequence), 0) FROM conversation_changes WHERE chat_id = ?1",
            params![chat_id],
            |row| row.get(0),
        )?;
        let mut statement = tx.prepare(
            "SELECT id, chat_id, user_text, ai_text, provider, model, fallback_provider,
                    created_at, agent_activity_json, status FROM interaction_memories
             WHERE chat_id = ?1 AND (?2 IS NULL OR id < ?2)
             ORDER BY id DESC LIMIT ?3",
        )?;
        let page_size = limit.clamp(1, 200);
        let rows = statement.query_map(
            params![chat_id, before_id, page_size as i64 + 1],
            interaction_row,
        )?;
        let mut interactions = rows.collect::<Result<Vec<_>, _>>()?;
        let has_older = interactions.len() > page_size;
        if has_older {
            interactions.pop();
        }
        interactions.reverse();
        drop(statement);
        tx.commit()?;
        Ok(ConversationSnapshot {
            interactions,
            cursor,
            has_older,
        })
    }

    pub fn recent_interactions(&self, limit: usize) -> Result<Vec<InteractionMemory>, MemoryError> {
        self.recent_interactions_for_chat(DEFAULT_CONVERSATION_ID, limit)
    }

    pub fn recent_interactions_for_chat(
        &self,
        chat_id: &str,
        limit: usize,
    ) -> Result<Vec<InteractionMemory>, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        ensure_builtin_chat_sessions(&connection)?;
        let mut statement = connection.prepare(
            "SELECT id, chat_id, user_text, ai_text, provider, model, fallback_provider, created_at, agent_activity_json, status
             FROM interaction_memories
             WHERE chat_id = ?1
             ORDER BY id DESC
             LIMIT ?2",
        )?;
        let rows = statement.query_map(params![chat_id, limit as i64], interaction_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn recent_completed_interactions_for_chat(
        &self,
        chat_id: &str,
        limit: usize,
    ) -> Result<Vec<InteractionMemory>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, chat_id, user_text, ai_text, provider, model, fallback_provider,
                    created_at, agent_activity_json, status FROM interaction_memories
             WHERE chat_id = ?1 AND status = 'completed' ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(
            params![normalized_chat_id(chat_id), limit as i64],
            interaction_row,
        )?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Returns the complete transcript for one conversation in display order.
    /// This deliberately has no caller supplied `LIMIT`: passing `usize::MAX`
    /// through SQLite's signed limit is not portable and can wrap on 64-bit
    /// platforms.
    pub fn interactions_for_chat(
        &self,
        chat_id: &str,
    ) -> Result<Vec<InteractionMemory>, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        ensure_builtin_chat_sessions(&connection)?;
        let mut statement = connection.prepare(
            "SELECT id, chat_id, user_text, ai_text, provider, model, fallback_provider, created_at, agent_activity_json, status
             FROM interaction_memories
             WHERE chat_id = ?1
             ORDER BY id ASC",
        )?;
        let rows = statement.query_map(params![chat_id], interaction_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Exports the execution trajectory for a given chat and optional run/interaction ID
    /// formatted according to the SWE-bench / Agent Protocol StandardTrajectoryRun v1.0.
    pub fn export_trajectory_json(
        &self,
        chat_id: &str,
        run_id_or_interaction_id: Option<&str>,
    ) -> Result<String, MemoryError> {
        let interactions = self.recent_interactions_for_chat(chat_id, 50)?;
        if interactions.is_empty() {
            return Err(MemoryError::Trajectory(format!(
                "No interactions found for chat '{chat_id}'"
            )));
        }

        let target = if let Some(id_query) = run_id_or_interaction_id {
            interactions.into_iter().find(|im| {
                if im.id.to_string() == id_query {
                    return true;
                }
                if let Some(act) = &im.agent_activity {
                    let act_str = act.to_string();
                    if act_str.contains(id_query) {
                        return true;
                    }
                }
                false
            })
        } else {
            interactions.into_iter().next()
        };

        let interaction = target.ok_or_else(|| {
            MemoryError::Trajectory(format!(
                "No interaction matching identifier '{:?}' found for chat '{}'",
                run_id_or_interaction_id, chat_id
            ))
        })?;

        let activity_val = interaction.agent_activity.as_ref().ok_or_else(|| {
            MemoryError::Trajectory("No agent activity recorded for this interaction".into())
        })?;

        let events: Vec<crate::orchestration::AgentProgress> =
            serde_json::from_value(activity_val.clone()).map_err(|e| {
                MemoryError::Trajectory(format!("Failed to parse agent activity events: {e}"))
            })?;

        let fallback_run_id = format!("run-{}", interaction.id);
        let run =
            crate::orchestration::trajectory_schema::StandardTrajectoryRun::from_agent_activity(
                &interaction.chat_id,
                &fallback_run_id,
                &interaction.user_text,
                &interaction.model,
                &interaction.provider,
                &events,
            );

        run.to_json_pretty()
            .map_err(|e| MemoryError::Trajectory(format!("Failed to serialize trajectory: {e}")))
    }

    /// Full-text search over `chat_id`'s past interactions for the turns most
    /// relevant to `query` (BM25 ranked), skipping the `exclude_recent` newest
    /// rows since those are already injected verbatim elsewhere. Returns
    /// `Ok(vec![])` without touching the database when `query` yields no usable
    /// search token.
    pub fn recall_interactions(
        &self,
        chat_id: &str,
        query: &str,
        exclude_recent: usize,
        limit: usize,
    ) -> Result<Vec<InteractionMemory>, MemoryError> {
        let Some(match_query) = fts_match_query(query) else {
            return Ok(Vec::new());
        };
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT m.id, m.chat_id, m.user_text, m.ai_text, m.provider, m.model,
                    m.fallback_provider, m.created_at, m.agent_activity_json, m.status
             FROM interaction_fts
             JOIN interaction_memories m ON m.id = interaction_fts.rowid
             WHERE interaction_fts MATCH ?1
               AND m.chat_id = ?2
               AND m.status = 'completed'
               AND m.id NOT IN (
                 SELECT id FROM interaction_memories
                 WHERE chat_id = ?2 ORDER BY id DESC LIMIT ?3
               )
              ORDER BY bm25(interaction_fts)
              LIMIT ?4",
        )?;
        let rows = statement.query_map(
            params![match_query, chat_id, exclude_recent as i64, limit as i64],
            interaction_row,
        )?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Searches past completed interactions across ALL chat sessions (BM25 FTS5 ranked,
    /// falling back to Unicode-aware case-insensitive substring matching for Thai/CJK
    /// or punctuation-heavy queries).
    pub fn recall_interactions_global(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<InteractionMemory>, MemoryError> {
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let connection = self.connection()?;
        let mut results = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        if let Some(match_query) = fts_match_query(trimmed)
            && let Ok(mut statement) = connection.prepare(
                "SELECT m.id, m.chat_id, m.user_text, m.ai_text, m.provider, m.model,
                        m.fallback_provider, m.created_at, m.agent_activity_json, m.status
                 FROM interaction_fts
                 JOIN interaction_memories m ON m.id = interaction_fts.rowid
                 WHERE interaction_fts MATCH ?1
                   AND m.status = 'completed'
                 ORDER BY bm25(interaction_fts)
                 LIMIT ?2",
            )
            && let Ok(rows) =
                statement.query_map(params![match_query, limit as i64], interaction_row)
        {
            for item in rows.flatten() {
                if seen_ids.insert(item.id) {
                    results.push(item);
                }
            }
        }

        if results.len() < limit {
            let query_lower = trimmed.to_lowercase();
            let mut stmt = connection.prepare(
                "SELECT id, chat_id, user_text, ai_text, provider, model,
                        fallback_provider, created_at, agent_activity_json, status
                 FROM interaction_memories
                 WHERE status = 'completed'
                 ORDER BY id DESC
                 LIMIT 200",
            )?;
            let rows = stmt.query_map([], interaction_row)?;
            for item in rows.flatten() {
                if results.len() >= limit {
                    break;
                }
                if seen_ids.contains(&item.id) {
                    continue;
                }
                if item.user_text.to_lowercase().contains(&query_lower)
                    || item.ai_text.to_lowercase().contains(&query_lower)
                {
                    seen_ids.insert(item.id);
                    results.push(item);
                }
            }
        }

        Ok(results)
    }

    pub fn set_interaction_agent_activity_json(
        &self,
        interaction_id: i64,
        activity_json: &str,
    ) -> Result<usize, MemoryError> {
        let connection = self.connection()?;
        Ok(connection.execute(
            "UPDATE interaction_memories
             SET agent_activity_json = ?2
             WHERE id = ?1",
            params![interaction_id, activity_json],
        )?)
    }

    pub fn clear_interactions(&self) -> Result<usize, MemoryError> {
        self.clear_interactions_for_chat(DEFAULT_CONVERSATION_ID)
    }

    pub fn clear_interactions_for_chat(&self, chat_id: &str) -> Result<usize, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        connection.execute(
            "DELETE FROM library_references WHERE chat_id = ?1",
            params![chat_id],
        )?;
        connection.execute(
            "DELETE FROM session_skill_reads WHERE chat_id = ?1",
            params![chat_id],
        )?;
        super::sessions::delete_cli_bridge_sessions_on_conn(&connection, &chat_id)?;
        let deleted = connection.execute(
            "DELETE FROM interaction_memories WHERE chat_id = ?1",
            params![chat_id],
        )?;
        crate::chat::clear_cli_session_for_chat(&chat_id);
        Ok(deleted)
    }

    pub fn truncate_interactions_from(
        &self,
        chat_id: &str,
        from_id: i64,
    ) -> Result<usize, MemoryError> {
        let chat_id = normalized_chat_id(chat_id);
        let connection = self.connection()?;
        let _ = connection.execute(
            "DELETE FROM conversation_source_attachments WHERE interaction_id IN (
                SELECT id FROM interaction_memories WHERE chat_id = ?1 AND id >= ?2
            )",
            params![chat_id, from_id],
        );
        let _ = super::sessions::delete_cli_bridge_sessions_on_conn(&connection, &chat_id);
        let deleted = connection.execute(
            "DELETE FROM interaction_memories WHERE chat_id = ?1 AND id >= ?2",
            params![chat_id, from_id],
        )?;
        crate::chat::clear_cli_session_for_chat(&chat_id);
        Ok(deleted)
    }
}

pub fn normalize_sqlite_utc_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.ends_with('Z') || trimmed.contains('+') {
        return trimmed.to_string();
    }
    if trimmed.len() >= 19 && trimmed.chars().nth(10) == Some(' ') {
        let mut s = trimmed.to_string();
        s.replace_range(10..11, "T");
        if !s.ends_with('Z') {
            s.push('Z');
        }
        return s;
    }
    if trimmed.len() >= 19 && trimmed.chars().nth(10) == Some('T') && !trimmed.ends_with('Z') {
        let mut s = trimmed.to_string();
        s.push('Z');
        return s;
    }
    trimmed.to_string()
}

pub(super) fn interaction_row(
    row: &rusqlite::Row<'_>,
) -> Result<InteractionMemory, rusqlite::Error> {
    let agent_activity = row
        .get::<_, Option<String>>(8)?
        .and_then(|raw| serde_json::from_str(&raw).ok());
    let raw_created: String = row.get(7)?;
    Ok(InteractionMemory {
        id: row.get(0)?,
        chat_id: row.get(1)?,
        user_text: row.get(2)?,
        ai_text: row.get(3)?,
        provider: row.get(4)?,
        model: row.get(5)?,
        fallback_provider: row.get(6)?,
        created_at: normalize_sqlite_utc_timestamp(&raw_created),
        status: row.get(9)?,
        agent_activity,
    })
}
