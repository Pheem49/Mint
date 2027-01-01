#[cfg(test)]
mod conversation_sync_tests {
    use super::super::*;
    use rusqlite::{Connection, params};
    #[test]
    fn concurrent_first_reads_wait_for_database_schema_initialization() {
        use std::sync::{Arc, Barrier};
        for _ in 0..3 {
            let root =
                std::env::temp_dir().join(format!("mint-schema-ordering-{}", uuid::Uuid::new_v4()));
            let store = super::super::MemoryStore::open(root.join("memory.sqlite"));
            let barrier = Arc::new(Barrier::new(16));
            let results = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..16)
                    .map(|_| {
                        let barrier = Arc::clone(&barrier);
                        let store = store.clone();
                        scope.spawn(move || {
                            barrier.wait();
                            store.learned_skills(100)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|handle| handle.join().unwrap())
                    .collect::<Vec<_>>()
            });
            let _ = std::fs::remove_dir_all(root);
            for result in results {
                assert!(result.is_ok(), "concurrent inventory read: {result:?}");
            }
        }
    }

    fn store() -> MemoryStore {
        MemoryStore::open(std::env::temp_dir().join(format!(
            "mint-conversation-sync-{}.sqlite",
            uuid::Uuid::new_v4()
        )))
    }

    #[test]
    fn listing_sessions_removes_empty_project_chat_placeholders() {
        let memory = store();
        memory
            .set_chat_session_workspace("conversation-empty", Some("/projects/demo"))
            .unwrap();
        memory
            .start_turn("conversation-used", "first message")
            .unwrap();

        let sessions = memory.list_chat_sessions().unwrap();

        assert!(
            !sessions
                .iter()
                .any(|session| session.id == "conversation-empty")
        );
        assert!(
            sessions
                .iter()
                .any(|session| session.id == "conversation-used")
        );
    }

    #[test]
    fn prompt_and_reply_use_one_id_and_emit_changes() {
        let memory = store();
        let first = memory.start_turn("cli::one", "hello").unwrap();
        let other_process = MemoryStore::open(memory.path.clone());
        let second = other_process.start_turn("cli::one", "next").unwrap();
        let other = memory.start_turn("cli::two", "separate").unwrap();
        assert!(memory.claim_turn("cli::one", first).unwrap());
        assert!(!other_process.claim_turn("cli::one", second).unwrap());
        assert!(memory.claim_turn("cli::two", other).unwrap());
        assert_eq!(
            memory
                .recent_completed_interactions_for_chat("cli::one", 3)
                .unwrap()
                .len(),
            0
        );

        memory
            .finish_turn(first, "world", "test", "model", None)
            .unwrap();
        assert!(other_process.claim_turn("cli::one", second).unwrap());
        memory
            .finish_turn(second, "done", "test", "model", None)
            .unwrap();

        let rows = memory.interactions_for_chat("cli::one").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, first);
        assert_eq!(rows[0].ai_text, "world");
        assert_eq!(rows[1].status, "completed");
        let changes = memory.conversation_changes("cli::one", 0, 100).unwrap();
        assert!(changes.changes.iter().any(|c| {
            c.interaction_id == first
                && c.interaction
                    .as_ref()
                    .is_some_and(|row| row.ai_text == "world")
        }));
        assert!(changes.changes.iter().all(|c| c.interaction_id != other));
        assert!(
            memory
                .conversation_changes("cli::one", changes.cursor, 100)
                .unwrap()
                .changes
                .is_empty()
        );
    }

    #[test]
    fn interrupted_turn_unblocks_queue_and_snapshot_pages() {
        let memory = store();
        let first = memory.start_turn("cli::one", "first").unwrap();
        let second = memory.start_turn("cli::one", "second").unwrap();
        assert!(memory.claim_turn("cli::one", first).unwrap());
        memory.end_turn(first, "interrupted").unwrap();
        assert!(memory.claim_turn("cli::one", second).unwrap());
        let page = memory.conversation_snapshot("cli::one", None, 1).unwrap();
        assert_eq!(page.interactions[0].id, second);
        assert!(page.has_older);
        let older = memory
            .conversation_snapshot("cli::one", Some(second), 1)
            .unwrap();
        assert_eq!(older.interactions[0].status, "interrupted");
        assert!(!older.has_older);
    }

    #[test]
    fn abandoned_turn_is_reported_after_lease_expires() {
        let memory = store();
        let id = memory.start_turn("cli::one", "unfinished").unwrap();
        assert!(memory.claim_turn("cli::one", id).unwrap());
        memory
            .connection()
            .unwrap()
            .execute(
                "UPDATE interaction_memories SET lease_until = 0 WHERE id = ?1",
                params![id],
            )
            .unwrap();
        let changes = memory.conversation_changes("cli::one", 0, 100).unwrap();
        assert_eq!(
            changes
                .changes
                .last()
                .unwrap()
                .interaction
                .as_ref()
                .unwrap()
                .status,
            "interrupted"
        );
        assert!(
            memory
                .finish_turn(id, "late", "test", "model", None)
                .is_err()
        );
    }

    #[test]
    fn old_completed_rows_migrate_without_losing_content() {
        let path = std::env::temp_dir().join(format!(
            "mint-conversation-legacy-{}.sqlite",
            uuid::Uuid::new_v4()
        ));
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE interaction_memories (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               chat_id TEXT NOT NULL DEFAULT 'conversation-default',
               user_text TEXT NOT NULL, ai_text TEXT NOT NULL,
               provider TEXT NOT NULL DEFAULT '', model TEXT NOT NULL DEFAULT '',
               fallback_provider TEXT DEFAULT NULL, keywords TEXT DEFAULT '',
               created_at DATETIME DEFAULT CURRENT_TIMESTAMP
             );
             INSERT INTO interaction_memories(chat_id, user_text, ai_text)
             VALUES ('cli::old', 'old prompt', 'old reply');",
            )
            .unwrap();
        drop(connection);
        let memory = MemoryStore::open(path);
        let rows = memory.interactions_for_chat("cli::old").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, "completed");
        assert_eq!(rows[0].ai_text, "old reply");
    }

    #[test]
    fn clearing_history_emits_tombstones_for_open_views() {
        let memory = store();
        let id = memory
            .add_interaction_for_chat("cli::one", "hello", "world", "test", "model")
            .unwrap();
        let cursor = memory.latest_conversation_sequence("cli::one").unwrap();
        memory.clear_interactions_for_chat("cli::one").unwrap();
        let changes = memory
            .conversation_changes("cli::one", cursor, 100)
            .unwrap();
        assert!(
            changes
                .changes
                .iter()
                .any(|change| change.interaction_id == id && change.interaction.is_none())
        );
    }

    #[test]
    fn truncate_interactions_from_deletes_specified_and_subsequent_rows() {
        let memory = store();
        let id1 = memory
            .add_interaction_for_chat("cli::test", "prompt 1", "reply 1", "test", "model")
            .unwrap();
        let id2 = memory
            .add_interaction_for_chat("cli::test", "prompt 2", "reply 2", "test", "model")
            .unwrap();
        let id3 = memory
            .add_interaction_for_chat("cli::test", "prompt 3", "reply 3", "test", "model")
            .unwrap();

        let cursor = memory.latest_conversation_sequence("cli::test").unwrap();
        let deleted_count = memory.truncate_interactions_from("cli::test", id2).unwrap();
        assert_eq!(deleted_count, 2);

        let remaining = memory.interactions_for_chat("cli::test").unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, id1);

        let changes = memory
            .conversation_changes("cli::test", cursor, 100)
            .unwrap();
        let tombstones: Vec<i64> = changes
            .changes
            .iter()
            .filter(|c| c.interaction.is_none())
            .map(|c| c.interaction_id)
            .collect();
        assert!(tombstones.contains(&id2));
        assert!(tombstones.contains(&id3));
        assert!(!tombstones.contains(&id1));
    }

    #[test]
    fn repeated_activity_saves_are_one_change_per_turn() {
        let memory = store();
        let first = memory.start_turn("cli::one", "first").unwrap();
        let second = memory.start_turn("cli::one", "second").unwrap();
        for step in 0..3 {
            memory
                .set_interaction_agent_activity_json(first, &format!("[{step}]"))
                .unwrap();
        }
        let page = memory.conversation_changes("cli::one", 0, 1).unwrap();
        assert!(page.has_more);
        assert_eq!(page.changes[0].interaction_id, second);
        let rest = memory
            .conversation_changes("cli::one", page.cursor, 10)
            .unwrap();
        assert_eq!(rest.changes.len(), 1);
        let row = rest.changes[0].interaction.as_ref().unwrap();
        assert_eq!(row.id, first);
        assert_eq!(row.agent_activity, Some(serde_json::json!([2])));
    }

    #[test]
    fn heartbeat_does_not_emit_visible_changes() {
        let memory = store();
        let id = memory.start_turn("cli::one", "hello").unwrap();
        assert!(memory.claim_turn("cli::one", id).unwrap());
        let cursor = memory.latest_conversation_sequence("cli::one").unwrap();
        memory.renew_turn(id).unwrap();
        assert!(
            memory
                .conversation_changes("cli::one", cursor, 100)
                .unwrap()
                .changes
                .is_empty()
        );
    }
}

#[cfg(test)]
mod scoped_chat_id_tests {
    use super::super::*;

    #[test]
    fn non_cli_ids_pass_through_unchanged() {
        assert_eq!(
            scoped_chat_id("conversation-default", Some("/tmp")),
            "conversation-default"
        );
        assert_eq!(
            scoped_chat_id("cli::subagent::search", Some("/tmp")),
            "cli::subagent::search"
        );
    }

    #[test]
    fn no_workspace_falls_back_to_the_plain_global_bucket() {
        assert_eq!(scoped_chat_id(CHAT_CLI_ID, None), CHAT_CLI_ID);
        assert_eq!(scoped_chat_id(CHAT_CLI_ID, Some("")), CHAT_CLI_ID);
        assert_eq!(scoped_chat_id(CHAT_CLI_ID, Some("   ")), CHAT_CLI_ID);
    }

    #[test]
    fn a_workspace_no_longer_changes_the_shared_cli_id() {
        let cwd = std::env::current_dir().unwrap();
        let path = cwd.to_string_lossy().into_owned();
        assert_eq!(scoped_chat_id(CHAT_CLI_ID, Some(&path)), CHAT_CLI_ID);
    }

    #[test]
    fn scoping_is_idempotent() {
        let cwd = std::env::current_dir().unwrap();
        let path = cwd.to_string_lossy().into_owned();
        let once = scoped_chat_id(CHAT_CLI_ID, Some(&path));
        let twice = scoped_chat_id(&once, Some(&path));
        assert_eq!(once, twice);
    }

    #[test]
    fn is_cli_chat_id_excludes_subagents_but_includes_scoped_variants() {
        assert!(is_cli_chat_id(CHAT_CLI_ID));
        assert!(is_cli_chat_id("cli::abc123456789"));
        assert!(!is_cli_chat_id("cli::subagent::search"));
        assert!(!is_cli_chat_id("cli::abc123456789::subagent::search"));
        assert!(!is_cli_chat_id("conversation-default"));
    }

    use super::super::normalize_sqlite_utc_timestamp;

    #[test]
    fn test_normalize_sqlite_utc_timestamp() {
        assert_eq!(
            normalize_sqlite_utc_timestamp("2026-09-05 14:39:15"),
            "2026-09-05T14:39:15Z"
        );
        assert_eq!(
            normalize_sqlite_utc_timestamp("2026-09-05T14:39:15"),
            "2026-09-05T14:39:15Z"
        );
        assert_eq!(
            normalize_sqlite_utc_timestamp("2026-09-05T14:39:15Z"),
            "2026-09-05T14:39:15Z"
        );
        assert_eq!(
            normalize_sqlite_utc_timestamp("2026-09-05T14:39:15+07:00"),
            "2026-09-05T14:39:15+07:00"
        );
        assert_eq!(normalize_sqlite_utc_timestamp(""), "");
    }
}
