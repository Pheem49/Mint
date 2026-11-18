use rusqlite::{OptionalExtension, params};

use crate::search::text_embedding::{encode_embedding, fact_embedding_backend};

use super::sessions::normalized_chat_id;
use super::{Fact, LearnedSkill, MemoryError, MemoryStore};

impl MemoryStore {
    pub fn add_learned_skill(
        &self,
        name: &str,
        source_path: &str,
        content: &str,
    ) -> Result<LearnedSkill, MemoryError> {
        let connection = self.connection()?;
        connection.execute(
            "INSERT INTO learned_skills (name, source_path, content, updated_at)
             VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP)
             ON CONFLICT(source_path) DO UPDATE SET
               name = excluded.name,
               content = excluded.content,
               updated_at = CURRENT_TIMESTAMP",
            params![name, source_path, content],
        )?;
        Ok(connection.query_row(
            "SELECT id, name, source_path, content, created_at
             FROM learned_skills WHERE source_path = ?1",
            params![source_path],
            learned_skill_row,
        )?)
    }

    /// Source lookup for edit policy without loading every skill's full body.
    pub(crate) fn learned_skill_sources(&self) -> Result<Vec<String>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare("SELECT source_path FROM learned_skills")?;
        let rows = statement.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn learned_skills(&self, limit: usize) -> Result<Vec<LearnedSkill>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, name, source_path, content, created_at
             FROM learned_skills ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], learned_skill_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// A receipt contains the exact bytes returned by a successful full skill read.
    /// It is not a claim that the model still has those bytes in its context.
    pub fn record_skill_read(
        &self,
        chat_id: &str,
        path: &str,
        content: &str,
    ) -> Result<(), MemoryError> {
        self.connection()?.execute(
            "INSERT INTO session_skill_reads (chat_id, path, content) VALUES (?1, ?2, ?3)
             ON CONFLICT(chat_id, path) DO UPDATE SET content = excluded.content",
            params![normalized_chat_id(chat_id), path, content],
        )?;
        Ok(())
    }

    pub fn skill_read_content(
        &self,
        chat_id: &str,
        path: &str,
    ) -> Result<Option<String>, MemoryError> {
        Ok(self
            .connection()?
            .query_row(
                "SELECT content FROM session_skill_reads WHERE chat_id = ?1 AND path = ?2",
                params![normalized_chat_id(chat_id), path],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn delete_learned_skill(&self, identifier: &str) -> Result<usize, MemoryError> {
        let connection = self.connection()?;
        Ok(connection.execute(
            "DELETE FROM learned_skills
             WHERE CAST(id AS TEXT) = ?1 OR source_path = ?1 OR name = ?1",
            params![identifier],
        )?)
    }

    /// Inserts one durable fact. `scope` is `"user"` / `"preference"` (global,
    /// `project_path` must be `None`) or `"project"` (`project_path` set to the
    /// workspace it applies to). Returns `Some(id)` of the new row, or `None`
    /// when an identical live fact already exists (`idx_facts_dedup`).
    pub fn add_fact(
        &self,
        scope: &str,
        project_path: Option<&str>,
        body: &str,
        source_chat_id: Option<&str>,
        source_interaction_id: Option<i64>,
    ) -> Result<Option<i64>, MemoryError> {
        self.add_fact_for_agent(
            scope,
            project_path,
            body,
            source_chat_id,
            source_interaction_id,
            None,
        )
    }

    /// [`add_fact`] plus an `agent_id`: `Some(name)` quarantines the fact to that
    /// subagent (see [`Fact::agent_id`]); `None` is a shared fact. Also computes
    /// and stores the similarity embedding for the body.
    ///
    /// [`add_fact`]: Self::add_fact
    pub fn add_fact_for_agent(
        &self,
        scope: &str,
        project_path: Option<&str>,
        body: &str,
        source_chat_id: Option<&str>,
        source_interaction_id: Option<i64>,
        agent_id: Option<&str>,
    ) -> Result<Option<i64>, MemoryError> {
        let connection = self.connection()?;
        let embedding = encode_embedding(&fact_embedding_backend().embed(body));
        let changed = connection.execute(
            "INSERT INTO facts
               (scope, project_path, body, source_chat_id, source_interaction_id, agent_id, embedding)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT DO NOTHING",
            params![
                scope,
                project_path,
                body,
                source_chat_id,
                source_interaction_id,
                agent_id,
                embedding,
            ],
        )?;
        Ok((changed > 0).then(|| connection.last_insert_rowid()))
    }

    /// Live (non-superseded) facts relevant to `project_path`: all `user` /
    /// `preference` facts, plus `project` facts whose `project_path` matches.
    /// Shared facts only (`agent_id IS NULL`). Newest first.
    pub fn live_facts(&self, project_path: Option<&str>) -> Result<Vec<Fact>, MemoryError> {
        self.live_facts_for_agent(project_path, None)
    }

    /// [`live_facts`] scoped to a viewer: `agent_id = None` sees only shared
    /// facts; `agent_id = Some(name)` sees shared facts plus that subagent's own
    /// quarantined facts.
    ///
    /// [`live_facts`]: Self::live_facts
    pub fn live_facts_for_agent(
        &self,
        project_path: Option<&str>,
        agent_id: Option<&str>,
    ) -> Result<Vec<Fact>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, scope, project_path, body, created_at, updated_at, agent_id
             FROM facts
             WHERE superseded_by IS NULL
               AND (agent_id IS NULL OR agent_id = ?2)
               AND (scope IN ('user', 'preference')
                    OR (scope = 'project' AND project_path IS NOT NULL AND project_path = ?1))
             ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = statement.query_map(params![project_path, agent_id], fact_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Live quarantined facts (`agent_id IS NOT NULL`) relevant to `project_path`
    /// — the candidates the parent agent's restatement can promote (see
    /// [`MemoryStore::promote_fact`]) and what `/memory facts` shows as
    /// `via <subagent>`.
    pub fn quarantined_facts(&self, project_path: Option<&str>) -> Result<Vec<Fact>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, scope, project_path, body, created_at, updated_at, agent_id
             FROM facts
             WHERE superseded_by IS NULL
               AND agent_id IS NOT NULL
               AND (scope IN ('user', 'preference')
                    OR (scope = 'project' AND project_path IS NOT NULL AND project_path = ?1))
             ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = statement.query_map(params![project_path], fact_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Same rows as [`live_facts_for_agent`], each paired with its similarity
    /// vector — decoded from the stored blob, or recomputed from the body when
    /// the blob is missing (row predates the column) or the wrong width (written
    /// by a different embedding backend). One query, so ranking recall doesn't
    /// fan out into per-fact lookups.
    ///
    /// [`live_facts_for_agent`]: Self::live_facts_for_agent
    pub fn live_facts_with_embedding(
        &self,
        project_path: Option<&str>,
        agent_id: Option<&str>,
    ) -> Result<Vec<(Fact, Vec<f32>)>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, scope, project_path, body, created_at, updated_at, agent_id, embedding
             FROM facts
             WHERE superseded_by IS NULL
               AND (agent_id IS NULL OR agent_id = ?2)
               AND (scope IN ('user', 'preference')
                    OR (scope = 'project' AND project_path IS NOT NULL AND project_path = ?1))
             ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = statement.query_map(params![project_path, agent_id], fact_with_embedding_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// [`quarantined_facts`] each paired with its similarity vector, resolved the
    /// same way as [`live_facts_with_embedding`].
    ///
    /// [`quarantined_facts`]: Self::quarantined_facts
    pub fn quarantined_facts_with_embedding(
        &self,
        project_path: Option<&str>,
    ) -> Result<Vec<(Fact, Vec<f32>)>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, scope, project_path, body, created_at, updated_at, agent_id, embedding
             FROM facts
             WHERE superseded_by IS NULL
               AND agent_id IS NOT NULL
               AND (scope IN ('user', 'preference')
                    OR (scope = 'project' AND project_path IS NOT NULL AND project_path = ?1))
             ORDER BY updated_at DESC, id DESC",
        )?;
        let rows = statement.query_map(params![project_path], fact_with_embedding_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Lifts a quarantined fact into the shared pool. Returns `true` if a row was
    /// actually promoted (it existed and had a non-NULL `agent_id`).
    pub fn promote_fact(&self, id: i64) -> Result<bool, MemoryError> {
        let connection = self.connection()?;
        let changed = connection.execute(
            "UPDATE facts SET agent_id = NULL, updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1 AND agent_id IS NOT NULL AND superseded_by IS NULL",
            params![id],
        )?;
        Ok(changed > 0)
    }

    /// Most recent facts regardless of scope or workspace, for `/memory facts`.
    pub fn list_facts(&self, limit: usize) -> Result<Vec<Fact>, MemoryError> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT id, scope, project_path, body, created_at, updated_at, agent_id
             FROM facts WHERE superseded_by IS NULL
             ORDER BY updated_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], fact_row)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
    }

    /// Marks `old_id` as no longer live. `new_id` records which fact replaced it;
    /// pass `None` for a plain retraction, stored as the sentinel `-1` so the row
    /// still counts as superseded (a real `NULL` would leave it live).
    pub fn supersede_fact(&self, old_id: i64, new_id: Option<i64>) -> Result<(), MemoryError> {
        let connection = self.connection()?;
        connection.execute(
            "UPDATE facts SET superseded_by = ?2, updated_at = CURRENT_TIMESTAMP
             WHERE id = ?1 AND superseded_by IS NULL",
            params![old_id, new_id.unwrap_or(-1)],
        )?;
        Ok(())
    }

    /// Hard-deletes facts matching `identifier` — an exact id, or a substring of
    /// the body. Returns the number of rows removed.
    pub fn forget_fact(&self, identifier: &str) -> Result<usize, MemoryError> {
        let connection = self.connection()?;
        Ok(connection.execute(
            "DELETE FROM facts
             WHERE CAST(id AS TEXT) = ?1 OR body LIKE '%' || ?1 || '%'",
            params![identifier],
        )?)
    }

}

fn learned_skill_row(row: &rusqlite::Row<'_>) -> Result<LearnedSkill, rusqlite::Error> {
    let content: String = row.get(3)?;
    let description = crate::skills::parse_skill_description(&content);
    Ok(LearnedSkill {
        id: row.get(0)?,
        name: row.get(1)?,
        source_path: row.get(2)?,
        content,
        created_at: row.get(4)?,
        description,
        is_workspace: false,
    })
}

/// Turns free-form user text into a safe FTS5 `MATCH` string for the `trigram`
/// tokenizer: pulls out alphanumeric runs (Unicode-aware, so Thai counts) of at
/// least 3 chars — the trigram minimum — lowercases and dedupes them, caps at
/// 12, and quotes each so it is treated as a literal (a `"` can never appear in
/// a token, so this can't inject FTS operators). `None` if nothing usable is
/// left, so the caller can skip the query entirely.
pub(super) fn fts_match_query(query: &str) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut tokens: Vec<String> = Vec::new();
    for raw in query.split(|c: char| !c.is_alphanumeric()) {
        if raw.chars().count() < 3 {
            continue;
        }
        let token = raw.to_lowercase();
        if seen.insert(token.clone()) {
            tokens.push(token);
            if tokens.len() == 12 {
                break;
            }
        }
    }
    if tokens.is_empty() {
        return None;
    }
    Some(
        tokens
            .iter()
            .map(|t| format!("\"{t}\""))
            .collect::<Vec<_>>()
            .join(" OR "),
    )
}

fn fact_row(row: &rusqlite::Row<'_>) -> Result<Fact, rusqlite::Error> {
    Ok(Fact {
        id: row.get(0)?,
        scope: row.get(1)?,
        project_path: row.get(2)?,
        body: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        agent_id: row.get(6)?,
    })
}

/// Row mapper for the `SELECT … , embedding` fact queries: the [`Fact`] plus a
/// usable similarity vector, recomputing from the body when the stored blob is
/// absent or the wrong width for the current backend.
fn fact_with_embedding_row(row: &rusqlite::Row<'_>) -> Result<(Fact, Vec<f32>), rusqlite::Error> {
    let fact = fact_row(row)?;
    let backend = fact_embedding_backend();
    let vector = row
        .get::<_, Option<Vec<u8>>>(7)?
        .and_then(|bytes| crate::search::text_embedding::decode_embedding(&bytes).ok())
        .filter(|v| v.len() == backend.dim())
        .unwrap_or_else(|| backend.embed(&fact.body));
    Ok((fact, vector))
}


