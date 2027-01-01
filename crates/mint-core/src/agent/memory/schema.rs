use rusqlite::{Connection, params};

use super::{CHAT_CLI_ID, DEFAULT_CONVERSATION_ID, is_cli_chat_id};

fn migrate_json_history(connection: &Connection) -> Result<(), rusqlite::Error> {
    if cfg!(test) {
        return Ok(());
    }
    let config_dir = match dirs::config_dir() {
        Some(dir) => dir,
        None => return Ok(()),
    };
    let json_path = config_dir.join("mint").join("mint-chat-history.json");
    if !json_path.exists() {
        return Ok(());
    }

    let already_migrated: bool = connection
        .query_row(
            "SELECT 1 FROM user_profile WHERE key = 'json_history_migrated'",
            [],
            |_| Ok(true),
        )
        .unwrap_or(false);

    if already_migrated {
        return Ok(());
    }

    let file_content = match std::fs::read_to_string(&json_path) {
        Ok(content) => content,
        Err(_) => return Ok(()),
    };

    let messages: Vec<serde_json::Value> = match serde_json::from_str(&file_content) {
        Ok(msgs) => msgs,
        Err(_) => return Ok(()),
    };

    let mut i = 0;
    while i < messages.len() {
        let msg = &messages[i];
        let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("");

        if role == "user" {
            let user_text = msg
                .get("parts")
                .and_then(|p| p.as_array())
                .and_then(|arr| arr.first())
                .and_then(|first| first.get("text"))
                .and_then(|t| t.as_str())
                .unwrap_or("");

            let mut ai_text = "";
            let ai_text_buf;

            if i + 1 < messages.len() {
                let next_msg = &messages[i + 1];
                let next_role = next_msg.get("role").and_then(|r| r.as_str()).unwrap_or("");
                if next_role == "model" {
                    let raw_ai_text = next_msg
                        .get("parts")
                        .and_then(|p| p.as_array())
                        .and_then(|arr| arr.first())
                        .and_then(|first| first.get("text"))
                        .and_then(|t| t.as_str())
                        .unwrap_or("");

                    if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(raw_ai_text) {
                        if let Some(resp) = parsed.get("response").and_then(|r| r.as_str()) {
                            ai_text_buf = resp.to_string();
                            ai_text = &ai_text_buf;
                        } else {
                            ai_text = raw_ai_text;
                        }
                    } else {
                        ai_text = raw_ai_text;
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            } else {
                i += 1;
            }

            if !user_text.trim().is_empty() {
                let created_at = msg.get("timestamp").and_then(|t| t.as_str()).unwrap_or("");
                if !created_at.is_empty() {
                    let _ = connection.execute(
                        "INSERT INTO interaction_memories (user_text, ai_text, created_at)
                         VALUES (?1, ?2, ?3)",
                        params![user_text, ai_text, created_at],
                    );
                } else {
                    let _ = connection.execute(
                        "INSERT INTO interaction_memories (user_text, ai_text)
                         VALUES (?1, ?2)",
                        params![user_text, ai_text],
                    );
                }
            }
        } else {
            i += 1;
        }
    }

    let _ = connection.execute(
        "INSERT OR REPLACE INTO user_profile (key, value, updated_at)
         VALUES ('json_history_migrated', 'true', CURRENT_TIMESTAMP)",
        [],
    );

    Ok(())
}

pub(super) fn initialize(
    connection: &Connection,
    migrate_legacy_history: bool,
) -> Result<(), rusqlite::Error> {
    connection.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         CREATE TABLE IF NOT EXISTS user_profile (
           key TEXT PRIMARY KEY,
           value TEXT,
           updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS interaction_memories (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           chat_id TEXT NOT NULL DEFAULT 'conversation-default',
           user_text TEXT NOT NULL,
           ai_text TEXT NOT NULL,
           provider TEXT NOT NULL DEFAULT '',
           model TEXT NOT NULL DEFAULT '',
           fallback_provider TEXT DEFAULT NULL,
           keywords TEXT DEFAULT '',
           created_at DATETIME DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS conversation_changes (
           sequence INTEGER PRIMARY KEY AUTOINCREMENT,
           chat_id TEXT NOT NULL,
           interaction_id INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS conversation_source_attachments (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           interaction_id INTEGER NOT NULL,
           metadata TEXT NOT NULL,
           UNIQUE(interaction_id, metadata)
         );
         CREATE TRIGGER IF NOT EXISTS trg_interaction_sources_delete
         AFTER DELETE ON interaction_memories BEGIN
           DELETE FROM conversation_source_attachments WHERE interaction_id = OLD.id;
         END;
         CREATE INDEX IF NOT EXISTS idx_conversation_changes_chat_sequence
           ON conversation_changes(chat_id, sequence);
         CREATE INDEX IF NOT EXISTS idx_conversation_changes_chat_interaction
           ON conversation_changes(chat_id, interaction_id);
          CREATE TABLE IF NOT EXISTS chat_sessions (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL DEFAULT 'New chat',
            kind TEXT NOT NULL DEFAULT 'conversation',
            workspace_path TEXT DEFAULT NULL,
            git_branch TEXT DEFAULT NULL,
            main_language TEXT DEFAULT NULL,
            created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
            updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
          );
         CREATE TABLE IF NOT EXISTS learned_skills (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           name TEXT NOT NULL,
           source_path TEXT NOT NULL UNIQUE,
           content TEXT NOT NULL,
           created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
           updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS session_skill_reads (
           chat_id TEXT NOT NULL,
           path TEXT NOT NULL,
           content TEXT NOT NULL,
           PRIMARY KEY(chat_id, path)
         );
         CREATE TABLE IF NOT EXISTS workspace_sessions (
           workspace_path TEXT PRIMARY KEY,
           summary TEXT NOT NULL,
           verification TEXT NOT NULL DEFAULT '',
           updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
         );
         CREATE TABLE IF NOT EXISTS cli_bridge_sessions (
           provider TEXT NOT NULL,
           binary TEXT NOT NULL,
           model TEXT NOT NULL,
           workspace TEXT NOT NULL,
           read_only INTEGER NOT NULL,
           chat_id TEXT NOT NULL,
           session_id TEXT NOT NULL,
           updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
           PRIMARY KEY (provider, binary, model, workspace, read_only, chat_id)
         );
         CREATE INDEX IF NOT EXISTS idx_cli_bridge_sessions_chat_id
           ON cli_bridge_sessions(chat_id);
         CREATE TABLE IF NOT EXISTS facts (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           scope TEXT NOT NULL DEFAULT 'user',
           project_path TEXT DEFAULT NULL,
           body TEXT NOT NULL,
           source_chat_id TEXT DEFAULT NULL,
           source_interaction_id INTEGER DEFAULT NULL,
           created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
           updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
           superseded_by INTEGER DEFAULT NULL,
           agent_id TEXT DEFAULT NULL,
           embedding BLOB
         );
         CREATE INDEX IF NOT EXISTS idx_facts_live
           ON facts(scope, project_path) WHERE superseded_by IS NULL;
         CREATE TRIGGER IF NOT EXISTS trg_facts_touch
         AFTER UPDATE OF body, scope, project_path, superseded_by ON facts
         FOR EACH ROW WHEN NEW.updated_at = OLD.updated_at
         BEGIN
           UPDATE facts SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
         END;
         CREATE VIRTUAL TABLE IF NOT EXISTS interaction_fts USING fts5(
           user_text,
           ai_text,
           content='interaction_memories',
           content_rowid='id',
           tokenize='trigram'
         );
         CREATE TRIGGER IF NOT EXISTS trg_interaction_fts_ai
         AFTER INSERT ON interaction_memories BEGIN
           INSERT INTO interaction_fts(rowid, user_text, ai_text)
           VALUES (new.id, new.user_text, new.ai_text);
         END;
         CREATE TRIGGER IF NOT EXISTS trg_interaction_fts_ad
         AFTER DELETE ON interaction_memories BEGIN
           INSERT INTO interaction_fts(interaction_fts, rowid, user_text, ai_text)
           VALUES ('delete', old.id, old.user_text, old.ai_text);
         END;
         CREATE TRIGGER IF NOT EXISTS trg_interaction_fts_au
         AFTER UPDATE OF user_text, ai_text ON interaction_memories BEGIN
           INSERT INTO interaction_fts(interaction_fts, rowid, user_text, ai_text)
           VALUES ('delete', old.id, old.user_text, old.ai_text);
           INSERT INTO interaction_fts(rowid, user_text, ai_text)
           VALUES (new.id, new.user_text, new.ai_text);
         END;",
    )?;
    crate::library::initialize(connection)?;
    crate::coop::schema::initialize(connection)?;
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS usage_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            created_at INTEGER NOT NULL,
            date_key TEXT NOT NULL,
            chat_id TEXT,
            provider TEXT NOT NULL,
            model TEXT NOT NULL,
            auth_method TEXT NOT NULL,
            input_tokens INTEGER NOT NULL DEFAULT 0,
            output_tokens INTEGER NOT NULL DEFAULT 0,
            cached_tokens INTEGER NOT NULL DEFAULT 0,
            thinking_tokens INTEGER NOT NULL DEFAULT 0,
            estimated_cost_usd REAL NOT NULL DEFAULT 0.0
         );
         CREATE INDEX IF NOT EXISTS idx_usage_events_created_at ON usage_events(created_at);
         CREATE INDEX IF NOT EXISTS idx_usage_events_date_provider ON usage_events(date_key, provider);",
    )?;
    ensure_column(
        connection,
        "interaction_memories",
        "chat_id",
        "TEXT NOT NULL DEFAULT 'conversation-default'",
    )?;
    ensure_column(
        connection,
        "interaction_memories",
        "provider",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    ensure_column(
        connection,
        "interaction_memories",
        "model",
        "TEXT NOT NULL DEFAULT ''",
    )?;
    ensure_column(
        connection,
        "interaction_memories",
        "fallback_provider",
        "TEXT DEFAULT NULL",
    )?;
    ensure_column(
        connection,
        "interaction_memories",
        "agent_activity_json",
        "TEXT DEFAULT NULL",
    )?;
    ensure_column(
        connection,
        "interaction_memories",
        "status",
        "TEXT NOT NULL DEFAULT 'completed'",
    )?;
    ensure_column(
        connection,
        "interaction_memories",
        "lease_until",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    connection.execute_batch(
        "DROP TRIGGER IF EXISTS trg_interaction_fts_au;
         CREATE TRIGGER trg_interaction_fts_au
         AFTER UPDATE OF user_text, ai_text ON interaction_memories BEGIN
           INSERT INTO interaction_fts(interaction_fts, rowid, user_text, ai_text)
           VALUES ('delete', old.id, old.user_text, old.ai_text);
           INSERT INTO interaction_fts(rowid, user_text, ai_text)
           VALUES (new.id, new.user_text, new.ai_text);
         END;
         DROP TRIGGER IF EXISTS trg_conversation_change_update;
         CREATE TRIGGER IF NOT EXISTS trg_conversation_change_insert
         AFTER INSERT ON interaction_memories BEGIN
           INSERT INTO conversation_changes(chat_id, interaction_id) VALUES (new.chat_id, new.id);
         END;
         CREATE TRIGGER trg_conversation_change_update
         AFTER UPDATE OF user_text, ai_text, provider, model, fallback_provider,
                         status, agent_activity_json, chat_id ON interaction_memories BEGIN
           -- Readers only use a turn's latest change, and a running turn saves often.
           DELETE FROM conversation_changes
             WHERE chat_id = new.chat_id AND interaction_id = new.id;
           INSERT INTO conversation_changes(chat_id, interaction_id) VALUES (new.chat_id, new.id);
         END;
         CREATE TRIGGER IF NOT EXISTS trg_conversation_change_delete
         AFTER DELETE ON interaction_memories BEGIN
           INSERT INTO conversation_changes(chat_id, interaction_id) VALUES (old.chat_id, old.id);
         END;",
    )?;
    ensure_column(
        connection,
        "chat_sessions",
        "kind",
        "TEXT NOT NULL DEFAULT 'conversation'",
    )?;
    ensure_column(
        connection,
        "chat_sessions",
        "workspace_path",
        "TEXT DEFAULT NULL",
    )?;
    ensure_column(
        connection,
        "chat_sessions",
        "git_branch",
        "TEXT DEFAULT NULL",
    )?;
    ensure_column(
        connection,
        "chat_sessions",
        "main_language",
        "TEXT DEFAULT NULL",
    )?;
    // `agent_id` scopes a fact to the subagent that produced it (NULL = shared /
    // user-authored); `embedding` is the on-device similarity vector used for
    // relevance-ranked recall. Both are additive for databases created before
    // they existed.
    ensure_column(connection, "facts", "agent_id", "TEXT DEFAULT NULL")?;
    ensure_column(connection, "facts", "embedding", "BLOB")?;
    // The last turn a CLI session has seen, so a resume can carry the later ones.
    ensure_column(
        connection,
        "cli_bridge_sessions",
        "synced_interaction_id",
        "INTEGER DEFAULT NULL",
    )?;
    // The dedup uniqueness now keys on `agent_id` too, so a subagent's
    // quarantined fact and an identical shared one can coexist. Drop/recreate
    // rather than `IF NOT EXISTS` since the column set changed; it is a pure
    // derived index so rebuilding it is safe.
    connection.execute("DROP INDEX IF EXISTS idx_facts_dedup", [])?;
    connection.execute(
        "CREATE UNIQUE INDEX idx_facts_dedup
           ON facts(scope, ifnull(project_path, ''), ifnull(agent_id, ''), body)
           WHERE superseded_by IS NULL",
        [],
    )?;
    connection.execute(
        "UPDATE interaction_memories
         SET chat_id = ?1
         WHERE chat_id IS NULL OR trim(chat_id) = ''",
        params![DEFAULT_CONVERSATION_ID],
    )?;
    ensure_builtin_chat_sessions(connection)?;
    connection.execute(
        "UPDATE interaction_memories
         SET chat_id = ?1
         WHERE chat_id = ?2",
        params![CHAT_CLI_ID, DEFAULT_CONVERSATION_ID],
    )?;
    connection.execute(
        "CREATE INDEX IF NOT EXISTS idx_interaction_memories_chat_id_id
         ON interaction_memories(chat_id, id)",
        [],
    )?;
    // `keywords` was declared years ago but never read or written by any code
    // path — the FTS5 index below is what actually powers recall now. Drop it so
    // the column doesn't mislead. Needs SQLite >= 3.35 (bundled is far newer).
    drop_column_if_exists(connection, "interaction_memories", "keywords")?;
    if migrate_legacy_history {
        migrate_json_history(connection)?;
    }
    // One-time populate of `interaction_fts` for rows that predate it. The
    // triggers above keep it current from here on; this only needs to run once
    // per database, gated by a sentinel like `migrate_json_history` uses.
    let fts_backfilled: bool = connection
        .query_row(
            "SELECT 1 FROM user_profile WHERE key = 'interaction_fts_backfilled'",
            [],
            |_| Ok(true),
        )
        .unwrap_or(false);
    if !fts_backfilled {
        connection.execute(
            "INSERT INTO interaction_fts(interaction_fts) VALUES('rebuild')",
            [],
        )?;
        connection.execute(
            "INSERT OR REPLACE INTO user_profile (key, value, updated_at)
             VALUES ('interaction_fts_backfilled', 'true', CURRENT_TIMESTAMP)",
            [],
        )?;
    }

    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS background_tasks (
            id TEXT PRIMARY KEY,
            chat_id TEXT NOT NULL,
            repo_root TEXT NOT NULL,
            worktree_path TEXT NOT NULL,
            branch_name TEXT NOT NULL,
            base_branch TEXT NOT NULL,
            prompt TEXT NOT NULL,
            status TEXT NOT NULL,
            summary TEXT,
            error TEXT,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        CREATE INDEX IF NOT EXISTS idx_background_tasks_repo_status
            ON background_tasks(repo_root, status, updated_at DESC);",
    )?;
    Ok(())
}

fn ensure_column(
    connection: &Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), rusqlite::Error> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = statement.query_map([], |row| row.get::<_, String>(1))?;
    for existing in columns {
        if existing? == column {
            return Ok(());
        }
    }
    connection.execute(
        &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"),
        [],
    )?;
    Ok(())
}

/// Inverse of [`ensure_column`]: drops `column` from `table` if it is still
/// there, and is a no-op once it's gone. `ALTER TABLE ... DROP COLUMN` needs
/// SQLite >= 3.35.
fn drop_column_if_exists(
    connection: &Connection,
    table: &str,
    column: &str,
) -> Result<(), rusqlite::Error> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = statement.query_map([], |row| row.get::<_, String>(1))?;
    let mut present = false;
    for existing in columns {
        if existing? == column {
            present = true;
            break;
        }
    }
    if present {
        connection.execute(&format!("ALTER TABLE {table} DROP COLUMN {column}"), [])?;
    }
    Ok(())
}

pub(super) fn ensure_builtin_chat_sessions(connection: &Connection) -> Result<(), rusqlite::Error> {
    connection.execute(
        "INSERT OR IGNORE INTO chat_sessions (id, title, kind)
         VALUES (?1, 'cli', 'cli')",
        params![CHAT_CLI_ID],
    )?;
    connection.execute(
        "UPDATE chat_sessions
         SET title = 'cli', kind = 'cli'
         WHERE id = ?1",
        params![CHAT_CLI_ID],
    )?;
    connection.execute(
        "INSERT OR IGNORE INTO chat_sessions (id, title, kind)
         VALUES (?1, 'Conversation', 'conversation')",
        params![DEFAULT_CONVERSATION_ID],
    )?;
    Ok(())
}

pub(super) fn ensure_chat_session_row(
    connection: &Connection,
    chat_id: &str,
) -> Result<(), rusqlite::Error> {
    let (title, kind) = if chat_id == CHAT_CLI_ID {
        ("Chat CLI", "cli")
    } else if is_cli_chat_id(chat_id) {
        ("New chat", "cli")
    } else {
        ("New chat", "conversation")
    };
    connection.execute(
        "INSERT OR IGNORE INTO chat_sessions (id, title, kind)
         VALUES (?1, ?2, ?3)",
        params![chat_id, title, kind],
    )?;
    Ok(())
}
