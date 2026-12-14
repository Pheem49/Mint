//! SQLite schema initialization and idempotent starter seeding for Co-op.

use rusqlite::{Connection, OptionalExtension, params};

const SEED_PROFILE_KEY: &str = "coop_default_roster_seeded";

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

        CREATE TABLE IF NOT EXISTS coop_delegations (
            id TEXT PRIMARY KEY,
            run_id TEXT NOT NULL,
            room_id TEXT NOT NULL,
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

    seed_default_roster_if_needed(connection)?;
    sanitize_legacy_read_only_tools(connection)?;
    Ok(())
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
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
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

    let read_only_tools_json = serde_json::to_string(&default_read_only_tools()).unwrap_or_default();

    let starter_agents: &[(&str, &str, &str, &str, &str, &str, &str, Option<&str>)] = &[
        (
            "agent-atlas",
            "atlas",
            "Atlas",
            "Team lead",
            "#f59e0b",
            "◆",
            "You are Atlas, the Team Lead in this Co-op workspace. Break complex goals into crisp, parallelizable assignments for your teammates, synthesize progress, resolve blockers, and keep updates concise and actionable.",
            None,
        ),
        (
            "agent-forge",
            "forge",
            "Forge",
            "Builder",
            "#10b981",
            "■",
            "You are Forge, the Builder in this Co-op workspace. Inspect the codebase, implement clean minimal changes, run builds/tests to verify your work, and report exact file paths and verification results.",
            None,
        ),
        (
            "agent-scout",
            "scout",
            "Scout",
            "Research",
            "#38bdf8",
            "●",
            "You are Scout, the Researcher in this Co-op workspace. Investigate repositories, documentation, logs, and web sources thoroughly without mutating files, and report verified facts with citations.",
            Some(read_only_tools_json.as_str()),
        ),
        (
            "agent-pulse",
            "pulse",
            "Pulse",
            "Signals & QA",
            "#a855f7",
            "▲",
            "You are Pulse, the Signals & QA Reviewer in this Co-op workspace. Watch for edge cases, regressions, user-impact risks, and missing verification; produce crisp summaries and checklists.",
            Some(read_only_tools_json.as_str()),
        ),
    ];

    for (id, handle, name, role, color, avatar, prompt, tools_json) in starter_agents {
        connection.execute(
            "INSERT OR IGNORE INTO coop_agents
                (id, handle, name, role, color, avatar, system_prompt, tools_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, handle, name, role, color, avatar, prompt, tools_json],
        )?;
    }

    connection.execute(
        "INSERT OR IGNORE INTO coop_rooms
            (id, kind, name, topic, routing_mode, lead_agent_id, folder_name)
         VALUES ('room-general', 'channel', 'general', 'Multi-agent team room — send one goal and let the team split the work', 'lead', 'agent-atlas', 'Workspace')",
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
