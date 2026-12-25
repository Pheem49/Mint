//! SQLite persistence layer for Co-op agents, rooms, messages, runs, and delegations.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use crate::memory::normalize_sqlite_utc_timestamp;
use crate::{MemoryError, MemoryStore};

use super::schema::{derive_session_title_from_prompt, provider_identity};
use super::types::{
    CoopAgent, CoopAgentDraft, CoopDelegationTask, CoopMessage, CoopRoom, CoopRoomDraft,
    CoopRoomKind, CoopRoutingMode, CoopRunStatus, CoopSenderKind, CoopSession,
};

#[derive(Clone)]
pub struct CoopStore {
    memory: MemoryStore,
}

impl CoopStore {
    pub fn new(memory: MemoryStore) -> Self {
        Self { memory }
    }

    pub fn open_default() -> Result<Self, MemoryError> {
        Ok(Self::new(MemoryStore::open_default()?))
    }

    pub fn memory(&self) -> &MemoryStore {
        &self.memory
    }

    pub fn list_agents(&self) -> Result<Vec<CoopAgent>, MemoryError> {
        let conn = self.memory.connection()?;
        let mut stmt = conn.prepare(
            "SELECT id, handle, name, role, color, avatar, provider, model,
                    system_prompt, tools_json, source_subagent, created_at, updated_at
             FROM coop_agents
             ORDER BY created_at ASC, name ASC",
        )?;
        let rows = stmt.query_map([], map_agent_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn get_agent(&self, id: &str) -> Result<Option<CoopAgent>, MemoryError> {
        let conn = self.memory.connection()?;
        conn.query_row(
            "SELECT id, handle, name, role, color, avatar, provider, model,
                    system_prompt, tools_json, source_subagent, created_at, updated_at
             FROM coop_agents WHERE id = ?1",
            params![id],
            map_agent_row,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn save_agent(&self, draft: &CoopAgentDraft) -> Result<CoopAgent, MemoryError> {
        let name = draft.name.trim();
        if name.is_empty() {
            return Err(MemoryError::Coop("Agent name cannot be empty".into()));
        }
        let handle = sanitize_handle(if draft.handle.trim().is_empty() {
            name
        } else {
            draft.handle.trim()
        });
        if handle.is_empty() {
            return Err(MemoryError::Coop(
                "Agent handle must contain letters or numbers".into(),
            ));
        }

        let id = draft
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("agent-{}", Uuid::new_v4().simple()));
        let role = if draft.role.trim().is_empty() {
            "Agent"
        } else {
            draft.role.trim()
        };
        let provider = draft
            .provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let model = draft
            .model
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (_, default_handle, default_color) = provider
            .map(provider_identity)
            .unwrap_or_else(|| ("Agent".into(), "agent".into(), "#10b981"));
        let color = draft
            .color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_color);
        let avatar = draft
            .avatar
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(provider.unwrap_or(default_handle.as_str()));
        let tools_json = draft
            .tools
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| MemoryError::Coop(e.to_string()))?;

        let conn = self.memory.connection()?;

        // Ensure handle uniqueness if another agent already uses it.
        let unique_handle = resolve_unique_handle(&conn, &id, &handle)?;

        conn.execute(
            "INSERT INTO coop_agents
                (id, handle, name, role, color, avatar, provider, model, system_prompt, tools_json, source_subagent, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
             ON CONFLICT(id) DO UPDATE SET
                handle = excluded.handle,
                name = excluded.name,
                role = excluded.role,
                color = excluded.color,
                avatar = excluded.avatar,
                provider = excluded.provider,
                model = excluded.model,
                system_prompt = excluded.system_prompt,
                tools_json = excluded.tools_json,
                source_subagent = excluded.source_subagent,
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            params![
                id,
                unique_handle,
                name,
                role,
                color,
                avatar,
                provider,
                model,
                draft.system_prompt.trim(),
                tools_json,
                draft.source_subagent.as_deref(),
            ],
        )?;

        // Keep existing 1-on-1 DM room metadata in sync when an agent is renamed or changes role.
        let dm_room_id = dm_room_id_for_agent(&id);
        let _ = conn.execute(
            "UPDATE coop_rooms
                SET name = ?2, topic = ?3, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
              WHERE id = ?1 AND kind = 'dm'",
            params![dm_room_id, name, role],
        );

        self.get_agent(&id)?
            .ok_or_else(|| MemoryError::Coop("Failed to read back saved Co-op agent".into()))
    }

    pub fn delete_agent(&self, agent_id: &str) -> Result<bool, MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "DELETE FROM coop_room_members WHERE agent_id = ?1",
            params![agent_id],
        )?;
        conn.execute(
            "UPDATE coop_rooms SET lead_agent_id = NULL WHERE lead_agent_id = ?1",
            params![agent_id],
        )?;
        let dm_room_id = dm_room_id_for_agent(agent_id);
        conn.execute(
            "DELETE FROM coop_delegations WHERE room_id = ?1",
            params![dm_room_id],
        )?;
        conn.execute(
            "DELETE FROM coop_messages WHERE room_id = ?1",
            params![dm_room_id],
        )?;
        conn.execute(
            "DELETE FROM coop_runs WHERE room_id = ?1",
            params![dm_room_id],
        )?;
        conn.execute(
            "DELETE FROM coop_sessions WHERE room_id = ?1",
            params![dm_room_id],
        )?;
        conn.execute(
            "DELETE FROM coop_room_members WHERE room_id = ?1",
            params![dm_room_id],
        )?;
        conn.execute("DELETE FROM coop_rooms WHERE id = ?1", params![dm_room_id])?;
        let deleted = conn.execute("DELETE FROM coop_agents WHERE id = ?1", params![agent_id])?;
        Ok(deleted > 0)
    }

    pub fn import_subagent(
        &self,
        subagent_name: &str,
        workspace: Option<&Path>,
    ) -> Result<CoopAgent, MemoryError> {
        let def = crate::subagents::find_subagent(subagent_name, workspace)
            .ok_or_else(|| MemoryError::Coop(format!("Subagent '{subagent_name}' not found")))?;
        let display_name = title_case_slug(&def.name);
        let role = if def.description.trim().is_empty() {
            "Specialist".to_string()
        } else {
            def.description
                .split(['—', '-', '.', ':'])
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().count() <= 28)
                .unwrap_or("Specialist")
                .to_string()
        };
        let (_, _, default_color) = def
            .provider
            .as_deref()
            .map(provider_identity)
            .unwrap_or_else(|| ("Agent".into(), "agent".into(), "#10b981"));

        let draft = CoopAgentDraft {
            id: None,
            handle: def.name.clone(),
            name: display_name,
            role,
            color: Some(default_color.to_string()),
            avatar: def.provider.clone(),
            provider: def.provider,
            model: def.model,
            system_prompt: def.system_prompt,
            tools: def.tools,
            source_subagent: Some(def.name),
        };
        self.save_agent(&draft)
    }

    pub fn list_rooms(&self) -> Result<Vec<CoopRoom>, MemoryError> {
        let conn = self.memory.connection()?;
        let mut stmt = conn.prepare(
            "SELECT r.id, r.kind, r.name, r.topic, r.workspace_path, r.routing_mode,
                    r.lead_agent_id, r.folder_name, r.last_read_at, r.created_at, r.updated_at,
                    (SELECT m.content FROM coop_messages m WHERE m.room_id = r.id ORDER BY m.id DESC LIMIT 1) AS last_preview,
                    (SELECT m.created_at FROM coop_messages m WHERE m.room_id = r.id ORDER BY m.id DESC LIMIT 1) AS last_msg_at
             FROM coop_rooms r
             ORDER BY CASE WHEN r.kind = 'channel' THEN 0 ELSE 1 END,
                      COALESCE(last_msg_at, r.updated_at) DESC,
                      r.name ASC",
        )?;

        let mut member_stmt = conn.prepare(
            "SELECT room_id, agent_id FROM coop_room_members ORDER BY joined_at ASC, agent_id ASC",
        )?;
        let mut members_by_room: HashMap<String, Vec<String>> = HashMap::new();
        for row in
            member_stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        {
            let (room_id, agent_id) = row?;
            members_by_room.entry(room_id).or_default().push(agent_id);
        }

        let rows = stmt.query_map([], |row| {
            let id: String = row.get(0)?;
            let kind_raw: String = row.get(1)?;
            let mode_raw: String = row.get(5)?;
            let created_raw: String = row.get(9)?;
            let updated_raw: String = row.get(10)?;
            let last_preview: Option<String> = row.get(11)?;
            let last_msg_raw: Option<String> = row.get(12)?;
            Ok(CoopRoom {
                member_agent_ids: members_by_room.get(&id).cloned().unwrap_or_default(),
                id,
                kind: CoopRoomKind::parse(&kind_raw),
                name: row.get(2)?,
                topic: row.get(3)?,
                workspace_path: row.get(4)?,
                routing_mode: CoopRoutingMode::parse(&mode_raw),
                lead_agent_id: row.get(6)?,
                folder_name: row.get(7)?,
                last_read_at: row
                    .get::<_, Option<String>>(8)?
                    .map(|s| normalize_sqlite_utc_timestamp(&s)),
                last_message_preview: last_preview.map(|s| truncate_preview(&s, 96)),
                last_message_at: last_msg_raw.map(|s| normalize_sqlite_utc_timestamp(&s)),
                created_at: normalize_sqlite_utc_timestamp(&created_raw),
                updated_at: normalize_sqlite_utc_timestamp(&updated_raw),
            })
        })?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn get_room(&self, room_id: &str) -> Result<Option<CoopRoom>, MemoryError> {
        Ok(self.list_rooms()?.into_iter().find(|r| r.id == room_id))
    }

    pub fn save_room(&self, draft: &CoopRoomDraft) -> Result<CoopRoom, MemoryError> {
        let name = draft.name.trim();
        if name.is_empty() {
            return Err(MemoryError::Coop("Room name cannot be empty".into()));
        }
        let id = draft
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("room-{}", Uuid::new_v4().simple()));
        let topic = draft.topic.as_deref().map(str::trim).unwrap_or("");
        let workspace_path = draft
            .workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let routing_mode = draft.routing_mode.unwrap_or(CoopRoutingMode::Lead);

        let mut dedup_members: Vec<String> = Vec::new();
        for m in &draft.member_agent_ids {
            let trimmed = m.trim();
            if !trimmed.is_empty() && !dedup_members.iter().any(|e| e == trimmed) {
                dedup_members.push(trimmed.to_string());
            }
        }
        let lead_agent_id = draft
            .lead_agent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .filter(|s| dedup_members.is_empty() || dedup_members.iter().any(|m| m == s))
            .map(ToString::to_string)
            .or_else(|| dedup_members.first().cloned());

        let conn = self.memory.connection()?;
        conn.execute(
            "INSERT INTO coop_rooms
                (id, kind, name, topic, workspace_path, routing_mode, lead_agent_id, folder_name, updated_at)
             VALUES (?1, 'channel', ?2, ?3, ?4, ?5, ?6, ?7, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                topic = excluded.topic,
                workspace_path = excluded.workspace_path,
                routing_mode = excluded.routing_mode,
                lead_agent_id = excluded.lead_agent_id,
                folder_name = excluded.folder_name,
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            params![
                id,
                name,
                topic,
                workspace_path,
                routing_mode.as_str(),
                lead_agent_id,
                draft.folder_name.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            ],
        )?;

        conn.execute(
            "DELETE FROM coop_room_members WHERE room_id = ?1",
            params![id],
        )?;
        for agent_id in &dedup_members {
            conn.execute(
                "INSERT OR IGNORE INTO coop_room_members (room_id, agent_id) VALUES (?1, ?2)",
                params![id, agent_id],
            )?;
        }

        self.get_room(&id)?
            .ok_or_else(|| MemoryError::Coop("Failed to read back saved Co-op room".into()))
    }

    pub fn delete_room(&self, room_id: &str) -> Result<bool, MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "DELETE FROM coop_delegations WHERE room_id = ?1",
            params![room_id],
        )?;
        conn.execute(
            "DELETE FROM coop_messages WHERE room_id = ?1",
            params![room_id],
        )?;
        conn.execute("DELETE FROM coop_runs WHERE room_id = ?1", params![room_id])?;
        conn.execute(
            "DELETE FROM coop_sessions WHERE room_id = ?1",
            params![room_id],
        )?;
        conn.execute(
            "DELETE FROM coop_room_members WHERE room_id = ?1",
            params![room_id],
        )?;
        let deleted = conn.execute("DELETE FROM coop_rooms WHERE id = ?1", params![room_id])?;
        Ok(deleted > 0)
    }

    // ── Room Sessions ──

    pub fn list_sessions(&self, room_id: &str) -> Result<Vec<CoopSession>, MemoryError> {
        let conn = self.memory.connection()?;
        let mut stmt = conn.prepare(
            "SELECT s.id, s.room_id, s.title, s.created_at, s.updated_at,
                    (SELECT COUNT(*) FROM coop_messages m WHERE m.session_id = s.id) AS msg_count,
                    (SELECT content FROM coop_messages m WHERE m.session_id = s.id ORDER BY m.id DESC LIMIT 1) AS last_preview
             FROM coop_sessions s
             WHERE s.room_id = ?1
             ORDER BY s.updated_at DESC, s.created_at DESC",
        )?;
        let rows = stmt.query_map(params![room_id], map_session_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    pub fn get_session(&self, session_id: &str) -> Result<Option<CoopSession>, MemoryError> {
        let conn = self.memory.connection()?;
        conn.query_row(
            "SELECT s.id, s.room_id, s.title, s.created_at, s.updated_at,
                    (SELECT COUNT(*) FROM coop_messages m WHERE m.session_id = s.id) AS msg_count,
                    (SELECT content FROM coop_messages m WHERE m.session_id = s.id ORDER BY m.id DESC LIMIT 1) AS last_preview
             FROM coop_sessions s
             WHERE s.id = ?1",
            params![session_id],
            map_session_row,
        )
        .optional()
        .map_err(Into::into)
    }

    pub fn ensure_default_session(&self, room_id: &str) -> Result<CoopSession, MemoryError> {
        let existing = self.list_sessions(room_id)?;
        if let Some(first) = existing.into_iter().next() {
            return Ok(first);
        }
        self.create_session(room_id, None)
    }

    pub fn create_session(
        &self,
        room_id: &str,
        title: Option<&str>,
    ) -> Result<CoopSession, MemoryError> {
        if self.get_room(room_id)?.is_none() {
            return Err(MemoryError::Coop(format!(
                "Co-op room '{room_id}' not found"
            )));
        }
        let clean_title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("New session");
        let id = format!("sess-{}", Uuid::new_v4().simple());
        let conn = self.memory.connection()?;
        conn.execute(
            "INSERT INTO coop_sessions (id, room_id, title)
             VALUES (?1, ?2, ?3)",
            params![id, room_id, clean_title],
        )?;
        self.get_session(&id)?
            .ok_or_else(|| MemoryError::Coop("Failed to read back created Co-op session".into()))
    }

    pub fn rename_session(
        &self,
        session_id: &str,
        title: &str,
    ) -> Result<CoopSession, MemoryError> {
        let clean_title = title.trim();
        if clean_title.is_empty() {
            return Err(MemoryError::Coop("Session title cannot be empty".into()));
        }
        let conn = self.memory.connection()?;
        let updated = conn.execute(
            "UPDATE coop_sessions
             SET title = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = ?1",
            params![session_id, clean_title],
        )?;
        if updated == 0 {
            return Err(MemoryError::Coop(format!(
                "Co-op session '{session_id}' not found"
            )));
        }
        self.get_session(session_id)?
            .ok_or_else(|| MemoryError::Coop("Failed to read back renamed Co-op session".into()))
    }

    pub fn delete_session(&self, session_id: &str) -> Result<bool, MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "DELETE FROM coop_delegations WHERE session_id = ?1",
            params![session_id],
        )?;
        conn.execute(
            "DELETE FROM coop_messages WHERE session_id = ?1",
            params![session_id],
        )?;
        conn.execute(
            "DELETE FROM coop_runs WHERE session_id = ?1",
            params![session_id],
        )?;
        let deleted = conn.execute(
            "DELETE FROM coop_sessions WHERE id = ?1",
            params![session_id],
        )?;
        Ok(deleted > 0)
    }

    pub fn get_or_create_dm_room(
        &self,
        agent_id: &str,
        workspace_path: Option<&str>,
    ) -> Result<CoopRoom, MemoryError> {
        let agent = self
            .get_agent(agent_id)?
            .ok_or_else(|| MemoryError::Coop(format!("Co-op agent '{agent_id}' not found")))?;
        let room_id = dm_room_id_for_agent(&agent.id);
        let conn = self.memory.connection()?;
        let clean_ws = workspace_path.map(str::trim).filter(|s| !s.is_empty());

        conn.execute(
            "INSERT INTO coop_rooms
                (id, kind, name, topic, workspace_path, routing_mode, lead_agent_id)
             VALUES (?1, 'dm', ?2, ?3, ?4, 'lead', ?5)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                topic = excluded.topic,
                workspace_path = COALESCE(excluded.workspace_path, coop_rooms.workspace_path),
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            params![room_id, agent.name, agent.role, clean_ws, agent.id],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO coop_room_members (room_id, agent_id) VALUES (?1, ?2)",
            params![room_id, agent.id],
        )?;

        self.get_room(&room_id)?
            .ok_or_else(|| MemoryError::Coop("Failed to open Co-op DM room".into()))
    }

    pub fn list_messages(
        &self,
        room_id: &str,
        limit: usize,
    ) -> Result<Vec<CoopMessage>, MemoryError> {
        self.list_messages_for_session(room_id, None, limit)
    }

    pub fn list_messages_for_session(
        &self,
        room_id: &str,
        session_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<CoopMessage>, MemoryError> {
        let resolved_session = match session_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sid) => Some(sid.to_string()),
            None => self
                .list_sessions(room_id)?
                .into_iter()
                .next()
                .map(|s| s.id),
        };
        let conn = self.memory.connection()?;
        let cap = limit.clamp(1, 500) as i64;

        let mut delegations_by_run: HashMap<String, Vec<CoopDelegationTask>> = HashMap::new();
        if let Some(ref sid) = resolved_session {
            let mut del_stmt = conn.prepare(
                "SELECT id, run_id, agent_id, agent_handle, agent_name, instruction, status, summary, elapsed_ms
                 FROM coop_delegations
                 WHERE room_id = ?1 AND session_id = ?2
                 ORDER BY created_at ASC, id ASC",
            )?;
            for row in del_stmt.query_map(params![room_id, sid], map_delegation_row)? {
                let task = row?;
                delegations_by_run
                    .entry(task.run_id.clone())
                    .or_default()
                    .push(task);
            }
        } else {
            let mut del_stmt = conn.prepare(
                "SELECT id, run_id, agent_id, agent_handle, agent_name, instruction, status, summary, elapsed_ms
                 FROM coop_delegations
                 WHERE room_id = ?1
                 ORDER BY created_at ASC, id ASC",
            )?;
            for row in del_stmt.query_map(params![room_id], map_delegation_row)? {
                let task = row?;
                delegations_by_run
                    .entry(task.run_id.clone())
                    .or_default()
                    .push(task);
            }
        }

        let map_row = |row: &rusqlite::Row<'_>,
                       attached_runs: &mut std::collections::HashSet<String>|
         -> Result<CoopMessage, rusqlite::Error> {
            let sender_raw: String = row.get(4)?;
            let status_raw: String = row.get(14)?;
            let created_raw: String = row.get(17)?;
            let updated_raw: String = row.get(18)?;
            let run_id: Option<String> = row.get(3)?;
            let sender_kind = CoopSenderKind::parse(&sender_raw);
            let delegations = if sender_kind == CoopSenderKind::User {
                run_id
                    .as_ref()
                    .filter(|rid| attached_runs.insert((*rid).clone()))
                    .and_then(|rid| delegations_by_run.get(rid))
                    .cloned()
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            Ok(CoopMessage {
                id: row.get(0)?,
                room_id: row.get(1)?,
                session_id: row.get(2)?,
                run_id,
                sender_kind,
                agent_id: row.get(5)?,
                agent_handle: row.get(6)?,
                agent_name: row.get(7)?,
                agent_role: row.get(8)?,
                agent_color: row.get(9)?,
                agent_avatar: row.get(10)?,
                provider: row.get(11)?,
                model: row.get(12)?,
                content: row.get(13)?,
                status: CoopRunStatus::parse(&status_raw),
                agent_activity_json: row.get(15)?,
                delegations,
                parent_message_id: row.get(16)?,
                created_at: normalize_sqlite_utc_timestamp(&created_raw),
                updated_at: normalize_sqlite_utc_timestamp(&updated_raw),
            })
        };

        let mut attached_runs = std::collections::HashSet::new();
        if let Some(ref sid) = resolved_session {
            let mut stmt = conn.prepare(
                "SELECT id, room_id, session_id, run_id, sender_kind, agent_id, agent_handle, agent_name,
                        agent_role, agent_color, agent_avatar, provider, model, content, status,
                        agent_activity_json, parent_message_id, created_at, updated_at
                 FROM (
                    SELECT * FROM coop_messages WHERE room_id = ?1 AND session_id = ?2 ORDER BY id DESC LIMIT ?3
                 )
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![room_id, sid, cap], |row| {
                map_row(row, &mut attached_runs)
            })?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, room_id, session_id, run_id, sender_kind, agent_id, agent_handle, agent_name,
                        agent_role, agent_color, agent_avatar, provider, model, content, status,
                        agent_activity_json, parent_message_id, created_at, updated_at
                 FROM (
                    SELECT * FROM coop_messages WHERE room_id = ?1 ORDER BY id DESC LIMIT ?2
                 )
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map(params![room_id, cap], |row| {
                map_row(row, &mut attached_runs)
            })?;
            rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
        }
    }

    pub fn create_run(
        &self,
        run_id: &str,
        room_id: &str,
        trigger_message_id: i64,
        mode: &str,
    ) -> Result<(), MemoryError> {
        self.create_run_in_session(run_id, room_id, None, trigger_message_id, mode)
    }

    pub fn create_run_in_session(
        &self,
        run_id: &str,
        room_id: &str,
        session_id: Option<&str>,
        trigger_message_id: i64,
        mode: &str,
    ) -> Result<(), MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "INSERT INTO coop_runs (id, room_id, session_id, trigger_message_id, mode, status)
             VALUES (?1, ?2, ?3, ?4, ?5, 'running')",
            params![run_id, room_id, session_id, trigger_message_id, mode],
        )?;
        Ok(())
    }

    pub fn finish_run(&self, run_id: &str, status: CoopRunStatus) -> Result<(), MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "UPDATE coop_runs
             SET status = ?2, finished_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = ?1",
            params![run_id, status.as_str()],
        )?;
        Ok(())
    }

    pub fn insert_user_message(
        &self,
        room_id: &str,
        run_id: &str,
        content: &str,
    ) -> Result<CoopMessage, MemoryError> {
        let session = self.ensure_default_session(room_id)?;
        self.insert_user_message_in_session(room_id, &session.id, run_id, content)
    }

    pub fn insert_user_message_in_session(
        &self,
        room_id: &str,
        session_id: &str,
        run_id: &str,
        content: &str,
    ) -> Result<CoopMessage, MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "INSERT INTO coop_messages (room_id, session_id, run_id, sender_kind, content, status)
             VALUES (?1, ?2, ?3, 'user', ?4, 'completed')",
            params![room_id, session_id, run_id, content],
        )?;
        let id = conn.last_insert_rowid();
        // Auto-title session from the first user prompt if still using the default placeholder.
        let current_title: Option<String> = conn
            .query_row(
                "SELECT title FROM coop_sessions WHERE id = ?1",
                params![session_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(title) = current_title {
            let trimmed = title.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("new session") {
                let derived = derive_session_title_from_prompt(content);
                conn.execute(
                    "UPDATE coop_sessions
                     SET title = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                     WHERE id = ?1",
                    params![session_id, derived],
                )?;
            } else {
                conn.execute(
                    "UPDATE coop_sessions
                     SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                     WHERE id = ?1",
                    params![session_id],
                )?;
            }
        }
        conn.execute(
            "UPDATE coop_rooms SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?1",
            params![room_id],
        )?;
        self.get_message(id)?
            .ok_or_else(|| MemoryError::Coop("Failed to load inserted user message".into()))
    }

    pub fn insert_agent_message(
        &self,
        room_id: &str,
        run_id: &str,
        agent: &CoopAgent,
        provider: &str,
        model: &str,
        parent_message_id: Option<i64>,
    ) -> Result<CoopMessage, MemoryError> {
        let session = self.ensure_default_session(room_id)?;
        self.insert_agent_message_in_session(
            room_id,
            &session.id,
            run_id,
            agent,
            provider,
            model,
            parent_message_id,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn insert_agent_message_in_session(
        &self,
        room_id: &str,
        session_id: &str,
        run_id: &str,
        agent: &CoopAgent,
        provider: &str,
        model: &str,
        parent_message_id: Option<i64>,
    ) -> Result<CoopMessage, MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "INSERT INTO coop_messages
                (room_id, session_id, run_id, sender_kind, agent_id, agent_handle, agent_name, agent_role,
                 agent_color, agent_avatar, provider, model, content, status, parent_message_id)
             VALUES (?1, ?2, ?3, 'agent', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, '', 'streaming', ?12)",
            params![
                room_id,
                session_id,
                run_id,
                agent.id,
                agent.handle,
                agent.name,
                agent.role,
                agent.color,
                agent.avatar,
                provider,
                model,
                parent_message_id,
            ],
        )?;
        let id = conn.last_insert_rowid();
        self.get_message(id)?
            .ok_or_else(|| MemoryError::Coop("Failed to load inserted agent message".into()))
    }

    pub fn finish_agent_message(
        &self,
        message_id: i64,
        content: &str,
        status: CoopRunStatus,
        provider: &str,
        model: &str,
        agent_activity_json: Option<&str>,
    ) -> Result<CoopMessage, MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "UPDATE coop_messages
             SET content = ?2,
                 status = ?3,
                 provider = ?4,
                 model = ?5,
                 agent_activity_json = ?6,
                 updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = ?1",
            params![
                message_id,
                content,
                status.as_str(),
                provider,
                model,
                agent_activity_json,
            ],
        )?;
        conn.execute(
            "UPDATE coop_sessions
             SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = (SELECT session_id FROM coop_messages WHERE id = ?1)",
            params![message_id],
        )?;
        conn.execute(
            "UPDATE coop_rooms
             SET updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
             WHERE id = (SELECT room_id FROM coop_messages WHERE id = ?1)",
            params![message_id],
        )?;
        self.get_message(message_id)?
            .ok_or_else(|| MemoryError::Coop("Failed to load updated agent message".into()))
    }

    pub fn save_delegation(
        &self,
        room_id: &str,
        task: &CoopDelegationTask,
    ) -> Result<(), MemoryError> {
        self.save_delegation_in_session(room_id, None, task)
    }

    pub fn save_delegation_in_session(
        &self,
        room_id: &str,
        session_id: Option<&str>,
        task: &CoopDelegationTask,
    ) -> Result<(), MemoryError> {
        let conn = self.memory.connection()?;
        conn.execute(
            "INSERT INTO coop_delegations
                (id, run_id, room_id, session_id, agent_id, agent_handle, agent_name, instruction, status, summary, elapsed_ms, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
             ON CONFLICT(id) DO UPDATE SET
                status = excluded.status,
                summary = excluded.summary,
                elapsed_ms = excluded.elapsed_ms,
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            params![
                task.id,
                task.run_id,
                room_id,
                session_id,
                task.agent_id,
                task.agent_handle,
                task.agent_name,
                task.instruction,
                task.status.as_str(),
                task.summary.as_deref(),
                task.elapsed_ms.map(|v| v as i64),
            ],
        )?;
        Ok(())
    }

    fn get_message(&self, message_id: i64) -> Result<Option<CoopMessage>, MemoryError> {
        let conn = self.memory.connection()?;
        conn.query_row(
            "SELECT id, room_id, session_id, run_id, sender_kind, agent_id, agent_handle, agent_name,
                    agent_role, agent_color, agent_avatar, provider, model, content, status,
                    agent_activity_json, parent_message_id, created_at, updated_at
             FROM coop_messages WHERE id = ?1",
            params![message_id],
            |row| {
                let sender_raw: String = row.get(4)?;
                let status_raw: String = row.get(14)?;
                let created_raw: String = row.get(17)?;
                let updated_raw: String = row.get(18)?;
                Ok(CoopMessage {
                    id: row.get(0)?,
                    room_id: row.get(1)?,
                    session_id: row.get(2)?,
                    run_id: row.get(3)?,
                    sender_kind: CoopSenderKind::parse(&sender_raw),
                    agent_id: row.get(5)?,
                    agent_handle: row.get(6)?,
                    agent_name: row.get(7)?,
                    agent_role: row.get(8)?,
                    agent_color: row.get(9)?,
                    agent_avatar: row.get(10)?,
                    provider: row.get(11)?,
                    model: row.get(12)?,
                    content: row.get(13)?,
                    status: CoopRunStatus::parse(&status_raw),
                    agent_activity_json: row.get(15)?,
                    delegations: Vec::new(),
                    parent_message_id: row.get(16)?,
                    created_at: normalize_sqlite_utc_timestamp(&created_raw),
                    updated_at: normalize_sqlite_utc_timestamp(&updated_raw),
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }
}

pub fn dm_room_id_for_agent(agent_id: &str) -> String {
    format!("dm-{agent_id}")
}

pub(crate) fn sanitize_handle(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().trim_start_matches('@').chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch.is_whitespace()) && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_end_matches('-').to_string()
}

fn resolve_unique_handle(
    conn: &rusqlite::Connection,
    self_id: &str,
    base: &str,
) -> Result<String, rusqlite::Error> {
    let mut candidate = base.to_string();
    let mut suffix = 2usize;
    loop {
        let clash: Option<String> = conn
            .query_row(
                "SELECT id FROM coop_agents WHERE lower(handle) = lower(?1) AND id != ?2",
                params![candidate, self_id],
                |r| r.get(0),
            )
            .optional()?;
        if clash.is_none() {
            return Ok(candidate);
        }
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
}

fn map_agent_row(row: &rusqlite::Row<'_>) -> Result<CoopAgent, rusqlite::Error> {
    let tools_raw: Option<String> = row.get(9)?;
    let tools = tools_raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(raw).ok());
    let created_raw: String = row.get(11)?;
    let updated_raw: String = row.get(12)?;
    Ok(CoopAgent {
        id: row.get(0)?,
        handle: row.get(1)?,
        name: row.get(2)?,
        role: row.get(3)?,
        color: row.get(4)?,
        avatar: row.get(5)?,
        provider: row.get(6)?,
        model: row.get(7)?,
        system_prompt: row.get(8)?,
        tools,
        source_subagent: row.get(10)?,
        created_at: normalize_sqlite_utc_timestamp(&created_raw),
        updated_at: normalize_sqlite_utc_timestamp(&updated_raw),
    })
}

fn map_session_row(row: &rusqlite::Row<'_>) -> Result<CoopSession, rusqlite::Error> {
    let created_raw: String = row.get(3)?;
    let updated_raw: String = row.get(4)?;
    let count_raw: i64 = row.get(5)?;
    let preview_raw: Option<String> = row.get(6)?;
    Ok(CoopSession {
        id: row.get(0)?,
        room_id: row.get(1)?,
        title: row.get(2)?,
        message_count: usize::try_from(count_raw).unwrap_or(0),
        last_message_preview: preview_raw
            .as_deref()
            .map(|raw| truncate_preview(raw, 80))
            .filter(|s| !s.is_empty()),
        created_at: normalize_sqlite_utc_timestamp(&created_raw),
        updated_at: normalize_sqlite_utc_timestamp(&updated_raw),
    })
}

fn map_delegation_row(row: &rusqlite::Row<'_>) -> Result<CoopDelegationTask, rusqlite::Error> {
    let status_raw: String = row.get(6)?;
    let elapsed_raw: Option<i64> = row.get(8)?;
    Ok(CoopDelegationTask {
        id: row.get(0)?,
        run_id: row.get(1)?,
        agent_id: row.get(2)?,
        agent_handle: row.get(3)?,
        agent_name: row.get(4)?,
        instruction: row.get(5)?,
        status: CoopRunStatus::parse(&status_raw),
        summary: row.get(7)?,
        elapsed_ms: elapsed_raw.and_then(|v| u64::try_from(v).ok()),
    })
}

fn title_case_slug(raw: &str) -> String {
    raw.split(['-', '_', ' '])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn truncate_preview(raw: &str, max_chars: usize) -> String {
    let single_line = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single_line.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}
