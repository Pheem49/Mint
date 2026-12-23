//! SQLite schema initialization and idempotent starter seeding for Co-op.

use rusqlite::{Connection, OptionalExtension, params};

const SEED_PROFILE_KEY: &str = "coop_default_roster_seeded";
const PROVIDER_IDENTITY_MIGRATION_KEY: &str = "coop_provider_identity_migrated_v1";

/// Canonical Co-op display identity `(name, handle, brand_color)` for a provider ID.
pub fn provider_identity(provider: &str) -> (String, String, &'static str) {
    let trimmed = provider.trim();
    if let Some(custom_id) = trimmed.strip_prefix("custom:") {
        let clean = custom_id.trim();
        let display = if clean.is_empty() {
            "Custom".to_string()
        } else {
            clean.to_string()
        };
        let handle: String = display
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let handle = handle.trim_matches('-').to_string();
        return (
            display,
            if handle.is_empty() {
                "custom".into()
            } else {
                handle
            },
            "#10b981",
        );
    }

    match trimmed.to_ascii_lowercase().as_str() {
        "gemini" => ("Gemini".into(), "gemini".into(), "#4285f4"),
        "anthropic" | "claude" => ("Claude".into(), "claude".into(), "#d97757"),
        "openai" => ("OpenAI".into(), "openai".into(), "#10a37f"),
        "opencode" => ("OpenCode".into(), "opencode".into(), "#38bdf8"),
        "deepseek" => ("DeepSeek".into(), "deepseek".into(), "#4d6bfe"),
        "openrouter" => ("OpenRouter".into(), "openrouter".into(), "#6366f1"),
        "huggingface" | "hf" => ("Hugging Face".into(), "huggingface".into(), "#f59e0b"),
        "ollama" => ("Ollama".into(), "ollama".into(), "#94a3b8"),
        "local_openai" | "lmstudio" => ("LM Studio".into(), "lmstudio".into(), "#8b5cf6"),
        "groq" => ("Groq".into(), "groq".into(), "#f97316"),
        other if !other.is_empty() => {
            let mut chars = other.chars();
            let display = match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => "Agent".into(),
            };
            (display, other.to_string(), "#10b981")
        }
        _ => ("Agent".into(), "agent".into(), "#10b981"),
    }
}

pub(crate) fn initialize(connection: &Connection) -> Result<(), rusqlite::Error> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS coop_agents (
            id TEXT PRIMARY KEY,
            handle TEXT NOT NULL UNIQUE,
            name TEXT NOT NULL,
            role TEXT NOT NULL DEFAULT 'Agent',
            color TEXT NOT NULL DEFAULT '#10b981',
            avatar TEXT NOT NULL DEFAULT '✦',
            provider TEXT,
            model TEXT,
            system_prompt TEXT NOT NULL DEFAULT '',
            tools_json TEXT,
            source_subagent TEXT,
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
            updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        );

        CREATE TABLE IF NOT EXISTS coop_rooms (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL DEFAULT 'channel',
            name TEXT NOT NULL,
            topic TEXT NOT NULL DEFAULT '',
            workspace_path TEXT,
            routing_mode TEXT NOT NULL DEFAULT 'lead',
            lead_agent_id TEXT,
            folder_name TEXT,
            last_read_at TEXT,
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
            updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        );

        CREATE TABLE IF NOT EXISTS coop_room_members (
            room_id TEXT NOT NULL,
            agent_id TEXT NOT NULL,
            joined_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
            PRIMARY KEY (room_id, agent_id)
        );
        CREATE INDEX IF NOT EXISTS idx_coop_room_members_agent ON coop_room_members(agent_id);

        CREATE TABLE IF NOT EXISTS coop_runs (
            id TEXT PRIMARY KEY,
            room_id TEXT NOT NULL,
            trigger_message_id INTEGER,
            mode TEXT NOT NULL DEFAULT 'lead',
            status TEXT NOT NULL DEFAULT 'running',
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
            finished_at TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_coop_runs_room ON coop_runs(room_id, created_at DESC);

        CREATE TABLE IF NOT EXISTS coop_messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            room_id TEXT NOT NULL,
            run_id TEXT,
            sender_kind TEXT NOT NULL,
            agent_id TEXT,
            agent_handle TEXT,
            agent_name TEXT,
            agent_role TEXT,
            agent_color TEXT,
            agent_avatar TEXT,
            provider TEXT,
            model TEXT,
            content TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'completed',
            agent_activity_json TEXT,
            parent_message_id INTEGER,
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
            updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        );
        CREATE INDEX IF NOT EXISTS idx_coop_messages_room ON coop_messages(room_id, id ASC);
        CREATE INDEX IF NOT EXISTS idx_coop_messages_run ON coop_messages(run_id);

        CREATE TABLE IF NOT EXISTS coop_sessions (
            id TEXT PRIMARY KEY,
            room_id TEXT NOT NULL,
            title TEXT NOT NULL DEFAULT 'New session',
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
            updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        );
        CREATE INDEX IF NOT EXISTS idx_coop_sessions_room ON coop_sessions(room_id, updated_at DESC);

        CREATE TABLE IF NOT EXISTS coop_delegations (
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL,
            room_id TEXT NOT NULL,
            session_id TEXT,
            agent_id TEXT NOT NULL,
            agent_handle TEXT NOT NULL,
            agent_name TEXT NOT NULL,
            instruction TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'queued',
            summary TEXT,
            elapsed_ms INTEGER,
            created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
            updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
        );
        CREATE INDEX IF NOT EXISTS idx_coop_delegations_run ON coop_delegations(run_id);",
    )?;

    add_column_if_missing(connection, "coop_messages", "session_id", "TEXT")?;
    add_column_if_missing(connection, "coop_runs", "session_id", "TEXT")?;
    add_column_if_missing(connection, "coop_delegations", "session_id", "TEXT")?;
    connection.execute(
        "CREATE INDEX IF NOT EXISTS idx_coop_messages_session ON coop_messages(room_id, session_id, id ASC)",
        [],
    )?;

    seed_default_roster_if_needed(connection)?;
    migrate_legacy_starter_agents_to_providers(connection)?;
    sanitize_legacy_read_only_tools(connection)?;
    backfill_legacy_coop_sessions(connection)?;
    Ok(())
}

fn add_column_if_missing(
    connection: &Connection,
    table: &str,
    column: &str,
    col_type: &str,
) -> Result<(), rusqlite::Error> {
    let pragma = format!("PRAGMA table_info({table})");
    let mut stmt = connection.prepare(&pragma)?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(Result::ok)
        .any(|name| name == column);
    drop(stmt);
    if !exists {
        let alter = format!("ALTER TABLE {table} ADD COLUMN {column} {col_type}");
        connection.execute(&alter, [])?;
    }
    Ok(())
}

/// Ensures every existing room with pre-session (`session_id IS NULL`) messages
/// receives a default session so historical conversations remain intact and isolated
/// from newly created sessions.
fn backfill_legacy_coop_sessions(connection: &Connection) -> Result<(), rusqlite::Error> {
    let mut stmt = connection
        .prepare("SELECT DISTINCT room_id FROM coop_messages WHERE session_id IS NULL")?;
    let room_ids: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(0))?
        .filter_map(Result::ok)
        .collect();
    drop(stmt);

    for room_id in room_ids {
        let session_id = format!("sess-legacy-{room_id}");
        let first_prompt: Option<String> = connection
            .query_row(
                "SELECT content FROM coop_messages
                 WHERE room_id = ?1 AND session_id IS NULL AND sender_kind = 'user'
                 ORDER BY id ASC LIMIT 1",
                params![room_id],
                |row| row.get(0),
            )
            .optional()?;
        let title = first_prompt
            .as_deref()
            .map(derive_session_title_from_prompt)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "Previous session".to_string());

        let (min_created, max_updated): (String, String) = connection.query_row(
            "SELECT COALESCE(MIN(created_at), strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
                        COALESCE(MAX(updated_at), strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
                 FROM coop_messages
                 WHERE room_id = ?1 AND session_id IS NULL",
            params![room_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;

        connection.execute(
            "INSERT OR IGNORE INTO coop_sessions (id, room_id, title, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, room_id, title, min_created, max_updated],
        )?;
        connection.execute(
            "UPDATE coop_messages SET session_id = ?2 WHERE room_id = ?1 AND session_id IS NULL",
            params![room_id, session_id],
        )?;
        connection.execute(
            "UPDATE coop_runs SET session_id = ?2 WHERE room_id = ?1 AND session_id IS NULL",
            params![room_id, session_id],
        )?;
        connection.execute(
            "UPDATE coop_delegations SET session_id = ?2 WHERE room_id = ?1 AND session_id IS NULL",
            params![room_id, session_id],
        )?;
    }
    Ok(())
}

pub(crate) fn derive_session_title_from_prompt(prompt: &str) -> String {
    let single_line = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    if single_line.is_empty() {
        return "New session".to_string();
    }
    // Strip leading `@handle` / `@all` mentions when meaningful task text follows.
    let mut tokens = single_line.split_whitespace().peekable();
    while let Some(tok) = tokens.peek() {
        if tok.starts_with('@') && tok.len() > 1 {
            tokens.next();
        } else {
            break;
        }
    }
    let remainder = tokens.collect::<Vec<_>>().join(" ");
    let base = if remainder.is_empty() {
        single_line
    } else {
        remainder
    };
    let mut chars = base.chars();
    let head: String = chars.by_ref().take(48).collect();
    if chars.next().is_some() {
        format!("{}…", head.trim_end())
    } else {
        head
    }
}

/// Canonical read-only tool preset derived directly from `crate::swarm::READ_ONLY_ACTIONS`
/// so read-only Co-op teammates are guaranteed to stay off the serialized write lane.
pub fn default_read_only_tools() -> Vec<String> {
    crate::swarm::READ_ONLY_ACTIONS
        .iter()
        .copied()
        .filter(|&action| action != "finish")
        .map(ToString::to_string)
        .collect()
}

/// Removes the legacy non-existent `"fetch_url"` entry from previously seeded
/// `coop_agents.tools_json` rows so existing read-only agents run in parallel.
fn sanitize_legacy_read_only_tools(connection: &Connection) -> Result<(), rusqlite::Error> {
    let mut stmt = connection.prepare(
        "SELECT id, tools_json FROM coop_agents WHERE tools_json LIKE '%\"fetch_url\"%'",
    )?;
    let rows: Vec<(String, String)> = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);

    for (id, raw_json) in rows {
        if let Ok(mut tools) = serde_json::from_str::<Vec<String>>(&raw_json) {
            let before = tools.len();
            tools.retain(|t| t != "fetch_url");
            if tools.len() != before
                && let Ok(cleaned) = serde_json::to_string(&tools)
            {
                connection.execute(
                    "UPDATE coop_agents SET tools_json = ?2 WHERE id = ?1",
                    params![id, cleaned],
                )?;
            }
        }
    }
    Ok(())
}

fn seed_default_roster_if_needed(connection: &Connection) -> Result<(), rusqlite::Error> {
    let seeded: Option<String> = connection
        .query_row(
            "SELECT value FROM user_profile WHERE key = ?1",
            params![SEED_PROFILE_KEY],
            |row| row.get(0),
        )
        .optional()?;
    if seeded.is_some() {
        return Ok(());
    }

    let read_only_tools_json =
        serde_json::to_string(&default_read_only_tools()).unwrap_or_default();

    let starter_agents: &[(&str, &str, &str, &str, &str, &str, &str, &str, Option<&str>)] = &[
        (
            "agent-gemini",
            "gemini",
            "Gemini",
            "Team lead",
            "#4285f4",
            "gemini",
            "gemini",
            "You are Gemini, the Team Lead in this Co-op workspace. Break complex goals into crisp, parallelizable assignments for your teammates, synthesize progress, resolve blockers, and keep updates concise and actionable.",
            None,
        ),
        (
            "agent-claude",
            "claude",
            "Claude",
            "Builder",
            "#d97757",
            "anthropic",
            "anthropic",
            "You are Claude, the Builder in this Co-op workspace. Inspect the codebase, implement clean minimal changes, run builds/tests to verify your work, and report exact file paths and verification results.",
            None,
        ),
        (
            "agent-openai",
            "openai",
            "OpenAI",
            "Research",
            "#10a37f",
            "openai",
            "openai",
            "You are OpenAI, the Researcher in this Co-op workspace. Investigate repositories, documentation, logs, and web sources thoroughly without mutating files, and report verified facts with citations.",
            Some(read_only_tools_json.as_str()),
        ),
        (
            "agent-opencode",
            "opencode",
            "OpenCode",
            "Signals & QA",
            "#38bdf8",
            "opencode",
            "opencode",
            "You are OpenCode, the Signals & QA Reviewer in this Co-op workspace. Watch for edge cases, regressions, user-impact risks, and missing verification; produce crisp summaries and checklists.",
            Some(read_only_tools_json.as_str()),
        ),
    ];

    for (id, handle, name, role, color, avatar, provider, prompt, tools_json) in starter_agents {
        connection.execute(
            "INSERT OR IGNORE INTO coop_agents
                (id, handle, name, role, color, avatar, provider, system_prompt, tools_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id, handle, name, role, color, avatar, provider, prompt, tools_json
            ],
        )?;
    }

    connection.execute(
        "INSERT OR IGNORE INTO coop_rooms
            (id, kind, name, topic, routing_mode, lead_agent_id, folder_name)
         VALUES ('room-general', 'channel', 'general', 'Multi-agent team room — send one goal and let the team split the work', 'lead', 'agent-gemini', 'Workspace')",
        [],
    )?;

    for (id, ..) in starter_agents {
        connection.execute(
            "INSERT OR IGNORE INTO coop_room_members (room_id, agent_id) VALUES ('room-general', ?1)",
            params![id],
        )?;
    }

    connection.execute(
        "INSERT OR REPLACE INTO user_profile (key, value, updated_at)
         VALUES (?1, '1', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
        params![SEED_PROFILE_KEY],
    )?;

    Ok(())
}

/// One-time migration that upgrades unmodified legacy starter teammates
/// (`Atlas`, `Forge`, `Scout`, `Pulse`) to provider-based identities
/// (`Gemini`, `Claude`, `OpenAI`, `OpenCode`) while preserving room memberships and history.
fn migrate_legacy_starter_agents_to_providers(
    connection: &Connection,
) -> Result<(), rusqlite::Error> {
    let migrated: Option<String> = connection
        .query_row(
            "SELECT value FROM user_profile WHERE key = ?1",
            params![PROVIDER_IDENTITY_MIGRATION_KEY],
            |row| row.get(0),
        )
        .optional()?;
    if migrated.is_some() {
        return Ok(());
    }

    let legacy_map: &[(&str, &str, &str, &str, &str, &str, &str, &str, &str)] = &[
        (
            "agent-atlas",
            "atlas",
            "Atlas",
            "gemini",
            "Gemini",
            "#4285f4",
            "gemini",
            "gemini",
            "You are Gemini, the Team Lead in this Co-op workspace. Break complex goals into crisp, parallelizable assignments for your teammates, synthesize progress, resolve blockers, and keep updates concise and actionable.",
        ),
        (
            "agent-forge",
            "forge",
            "Forge",
            "claude",
            "Claude",
            "#d97757",
            "anthropic",
            "anthropic",
            "You are Claude, the Builder in this Co-op workspace. Inspect the codebase, implement clean minimal changes, run builds/tests to verify your work, and report exact file paths and verification results.",
        ),
        (
            "agent-scout",
            "scout",
            "Scout",
            "openai",
            "OpenAI",
            "#10a37f",
            "openai",
            "openai",
            "You are OpenAI, the Researcher in this Co-op workspace. Investigate repositories, documentation, logs, and web sources thoroughly without mutating files, and report verified facts with citations.",
        ),
        (
            "agent-pulse",
            "pulse",
            "Pulse",
            "opencode",
            "OpenCode",
            "#38bdf8",
            "opencode",
            "opencode",
            "You are OpenCode, the Signals & QA Reviewer in this Co-op workspace. Watch for edge cases, regressions, user-impact risks, and missing verification; produce crisp summaries and checklists.",
        ),
    ];

    for (id, old_handle, old_name, new_handle, new_name, color, avatar, provider, new_prompt) in
        legacy_map
    {
        let existing: Option<(String, Option<String>, String)> = connection
            .query_row(
                "SELECT name, provider, system_prompt FROM coop_agents WHERE id = ?1 AND handle = ?2",
                params![id, old_handle],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((current_name, current_provider, current_prompt)) = existing else {
            continue;
        };
        let target_provider = current_provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(provider);
        let (resolved_name, base_handle, resolved_color) = if target_provider != *provider {
            provider_identity(target_provider)
        } else {
            ((*new_name).to_string(), (*new_handle).to_string(), *color)
        };
        // Disambiguate with `-2`, `-3`, ... if the target handle is already in use so
        // no legacy row gets permanently skipped by a collision.
        let mut resolved_handle = base_handle.clone();
        let mut suffix = 2u32;
        while connection
            .query_row(
                "SELECT id FROM coop_agents WHERE handle = ?1 AND id != ?2",
                params![resolved_handle, id],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .is_some()
        {
            resolved_handle = format!("{base_handle}-{suffix}");
            suffix += 1;
        }
        let next_prompt = if current_prompt.starts_with(&format!("You are {old_name},")) {
            if target_provider != *provider {
                current_prompt.replacen(
                    &format!("You are {old_name},"),
                    &format!("You are {resolved_name},"),
                    1,
                )
            } else {
                (*new_prompt).to_string()
            }
        } else {
            current_prompt
        };
        let next_name = if current_name.eq_ignore_ascii_case(old_name) {
            resolved_name
        } else {
            current_name
        };
        let next_avatar = if target_provider != *provider {
            target_provider
        } else {
            *avatar
        };

        connection.execute(
            "UPDATE coop_agents
                SET handle = ?2, name = ?3, color = ?4, avatar = ?5, provider = ?6, system_prompt = ?7,
                    updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
              WHERE id = ?1",
            params![
                id,
                resolved_handle,
                next_name,
                resolved_color,
                next_avatar,
                target_provider,
                next_prompt
            ],
        )?;

        let dm_id = format!("dm-{id}");
        connection.execute(
            "UPDATE coop_rooms
                SET name = ?2, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
              WHERE id = ?1 AND kind = 'dm'",
            params![dm_id, next_name],
        )?;
    }

    connection.execute(
        "INSERT OR REPLACE INTO user_profile (key, value, updated_at)
         VALUES (?1, '1', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
        params![PROVIDER_IDENTITY_MIGRATION_KEY],
    )?;

    Ok(())
}
