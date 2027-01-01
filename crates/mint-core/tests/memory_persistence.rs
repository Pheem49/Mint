use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use mint_core::{CHAT_CLI_ID, DEFAULT_CONVERSATION_ID, MemoryStore};

fn store(name: &str) -> MemoryStore {
    let path = test_path(name, "sqlite");
    let _ = std::fs::remove_file(&path);
    MemoryStore::open(path)
}

fn test_path(name: &str, extension: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "mint-core-integration-{name}-{}-{nanos}.{extension}",
        std::process::id(),
    ))
}

#[test]
fn stores_and_reads_profile_values() {
    let store = store("profile");
    store.set_profile("name", "Mint").unwrap();
    assert_eq!(store.get_profile("name").unwrap().as_deref(), Some("Mint"));
}

#[test]
fn stores_recent_interactions_with_provider_metadata() {
    let store = store("interactions");
    store
        .add_interaction_with_metadata("hello", "hi", "gemini", "gemini-test")
        .unwrap();
    store
        .add_interaction_for_chat_with_fallback(
            "",
            "question",
            "answer",
            "gemini",
            "gemini-test",
            Some("ollama"),
        )
        .unwrap();

    let interactions = store.recent_interactions(2).unwrap();
    assert_eq!(interactions[0].user_text, "question");
    assert_eq!(interactions[0].ai_text, "answer");
    assert_eq!(interactions[0].provider, "gemini");
    assert_eq!(interactions[0].model, "gemini-test");
    assert_eq!(interactions[0].fallback_provider, Some("ollama".to_owned()));

    assert_eq!(interactions[1].user_text, "hello");
    assert_eq!(interactions[1].fallback_provider, None);
}

#[test]
fn stores_and_reads_interaction_agent_activity() {
    let store = store("agent-activity");
    let interaction_id = store
        .add_interaction_with_metadata("hello", "hi", "gemini", "gemini-test")
        .unwrap();
    store
        .set_interaction_agent_activity_json(
            interaction_id,
            r#"[{"type":"Thought","data":{"thought":"step one"}}]"#,
        )
        .unwrap();

    let interactions = store.recent_interactions(1).unwrap();
    assert_eq!(interactions.len(), 1);
    let activity = interactions[0]
        .agent_activity
        .as_ref()
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    assert_eq!(activity.len(), 1);
    assert_eq!(
        activity[0].get("type").and_then(|value| value.as_str()),
        Some("Thought")
    );
}

#[test]
fn exports_trajectory_json_from_agent_activity() {
    let store = store("trajectory-export");
    let interaction_id = store
        .add_interaction_with_metadata(
            "Write hello world",
            "Done",
            "anthropic",
            "claude-3-7-sonnet",
        )
        .unwrap();
    store
        .set_interaction_agent_activity_json(
            interaction_id,
            r#"[{"type":"Thought","data":{"thought":"inspect code"}},{"type":"ToolEnd","data":{"action":"write_file","input":{"path":"src/main.rs"},"result":"Written successfully","elapsed_ms":45,"status":"success"}},{"type":"RunCompleted","data":{"summary":{"runId":"run-999","task":"Write hello world","outcome":"SUCCESS","totalTokens":500,"toolCallsCount":1,"filesChanged":["src/main.rs"],"filesCreated":["src/main.rs"],"durationSecs":1.2,"toolTimeline":[],"retriesCount":0}}}]"#,
        )
        .unwrap();

    let trajectory_json = store
        .export_trajectory_json("default", Some("run-999"))
        .unwrap();
    assert!(trajectory_json.contains("\"schemaVersion\": \"1.0\""));
    assert!(trajectory_json.contains("\"runId\": \"run-999\""));
    assert!(trajectory_json.contains("\"outcome\": \"SUCCESS\""));
    assert!(trajectory_json.contains("\"action\": \"write_file\""));
}

#[test]
fn preserves_chat_history_when_store_is_reopened() {
    let path = test_path("reopen-history", "sqlite");
    let _ = std::fs::remove_file(&path);
    let first = MemoryStore::open(&path);
    first
        .add_interaction_with_metadata("persist me", "still here", "openai", "gpt-test")
        .unwrap();
    drop(first);
    let interactions = MemoryStore::open(&path).recent_interactions(10).unwrap();
    assert_eq!(interactions[0].user_text, "persist me");
    assert_eq!(interactions[0].provider, "openai");
    let _ = std::fs::remove_file(path);
}

#[test]
fn clears_interactions() {
    let store = store("clear-interactions");
    store.add_interaction("hello", "hi").unwrap();
    assert_eq!(store.clear_interactions().unwrap(), 1);
    assert!(store.recent_interactions(10).unwrap().is_empty());
}

#[test]
fn keeps_cli_history_separate_from_conversation_history() {
    let store = store("chat-session-split");
    store
        .add_interaction_for_chat(CHAT_CLI_ID, "cli question", "cli answer", "openai", "gpt")
        .unwrap();
    store
        .add_interaction_for_chat(
            "conversation-test",
            "app question",
            "app answer",
            "gemini",
            "gemini-test",
        )
        .unwrap();

    let cli = store.recent_interactions_for_chat(CHAT_CLI_ID, 10).unwrap();
    let app = store
        .recent_interactions_for_chat("conversation-test", 10)
        .unwrap();

    assert_eq!(cli.len(), 1);
    assert_eq!(cli[0].chat_id, CHAT_CLI_ID);
    assert_eq!(cli[0].user_text, "cli question");
    assert_eq!(app.len(), 1);
    assert_eq!(app[0].chat_id, "conversation-test");
    assert_eq!(app[0].user_text, "app question");
}

#[test]
fn legacy_recent_interactions_use_default_conversation() {
    let store = store("default-conversation");
    store
        .add_interaction_with_metadata("default question", "default answer", "gemini", "test")
        .unwrap();
    store
        .add_interaction_for_chat(CHAT_CLI_ID, "cli question", "cli answer", "openai", "test")
        .unwrap();

    let default_items = store.recent_interactions(10).unwrap();
    assert_eq!(default_items.len(), 1);
    assert_eq!(default_items[0].chat_id, DEFAULT_CONVERSATION_ID);
    assert_eq!(default_items[0].user_text, "default question");
}

#[test]
fn deletes_conversation_without_deleting_cli_session() {
    let store = store("delete-conversation");
    store
        .add_interaction_for_chat("conversation-delete", "remove me", "ok", "gemini", "test")
        .unwrap();
    store
        .add_interaction_for_chat(CHAT_CLI_ID, "keep me", "ok", "openai", "test")
        .unwrap();

    assert_eq!(store.delete_chat_session("conversation-delete").unwrap(), 1);
    assert!(
        store
            .recent_interactions_for_chat("conversation-delete", 10)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store.recent_interactions_for_chat(CHAT_CLI_ID, 10).unwrap()[0].user_text,
        "keep me"
    );
    assert_eq!(store.delete_chat_session(CHAT_CLI_ID).unwrap(), 0);
}

#[test]
fn stores_workspace_session_summary() {
    let store = store("workspace-session");
    store
        .save_workspace_session("/tmp/project", "implemented", "cargo test")
        .unwrap();
    let session = store.workspace_session("/tmp/project").unwrap().unwrap();
    assert_eq!(session.summary, "implemented");
    assert_eq!(session.verification, "cargo test");
}

#[test]
fn adds_and_reads_live_facts() {
    let store = store("facts-roundtrip");
    let id = store
        .add_fact("user", None, "prefers TypeScript", None, None)
        .unwrap();
    assert!(id.is_some());

    // Exact duplicate of a live fact is a no-op.
    assert!(
        store
            .add_fact("user", None, "prefers TypeScript", None, None)
            .unwrap()
            .is_none()
    );

    let live = store.live_facts(None).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].body, "prefers TypeScript");
    assert_eq!(live[0].scope, "user");
}

#[test]
fn project_facts_are_scoped_to_their_workspace() {
    let store = store("facts-project-scope");
    store
        .add_fact("user", None, "global fact", None, None)
        .unwrap();
    store
        .add_fact("project", Some("/tmp/repo-a"), "uses pnpm", None, None)
        .unwrap();
    store
        .add_fact("project", Some("/tmp/repo-b"), "uses cargo", None, None)
        .unwrap();

    let in_a = store.live_facts(Some("/tmp/repo-a")).unwrap();
    let bodies: Vec<&str> = in_a.iter().map(|f| f.body.as_str()).collect();
    assert!(bodies.contains(&"global fact"));
    assert!(bodies.contains(&"uses pnpm"));
    assert!(!bodies.contains(&"uses cargo"));

    // No workspace → only global facts.
    let global_only = store.live_facts(None).unwrap();
    assert_eq!(global_only.len(), 1);
    assert_eq!(global_only[0].body, "global fact");
}

#[test]
fn superseding_a_fact_drops_it_from_live() {
    let store = store("facts-supersede");
    let old = store
        .add_fact("user", None, "deploys on Fridays", None, None)
        .unwrap()
        .unwrap();
    let new = store
        .add_fact("user", None, "never deploys on Fridays", None, None)
        .unwrap();
    store.supersede_fact(old, new).unwrap();

    let live = store.live_facts(None).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].body, "never deploys on Fridays");

    // The superseded body's dedup slot is freed, so it can be re-added.
    assert!(
        store
            .add_fact("user", None, "deploys on Fridays", None, None)
            .unwrap()
            .is_some()
    );
}

#[test]
fn agent_scoped_facts_are_quarantined_until_promoted() {
    let store = store("facts-agent-scope");
    store
        .add_fact("user", None, "shared fact", None, None)
        .unwrap();
    let quarantined = store
        .add_fact_for_agent(
            "user",
            None,
            "researcher-only fact",
            None,
            None,
            Some("researcher"),
        )
        .unwrap()
        .unwrap();

    // Main agent sees only the shared fact.
    let shared = store.live_facts_for_agent(None, None).unwrap();
    assert_eq!(shared.len(), 1);
    assert_eq!(shared[0].body, "shared fact");

    // The researcher subagent sees both; another subagent sees only shared.
    assert_eq!(
        store
            .live_facts_for_agent(None, Some("researcher"))
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        store
            .live_facts_for_agent(None, Some("planner"))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(store.quarantined_facts(None).unwrap().len(), 1);

    // Promotion moves it into the shared pool; a second call is a no-op, and a
    // never-quarantined fact cannot be promoted.
    assert!(store.promote_fact(quarantined).unwrap());
    assert!(!store.promote_fact(quarantined).unwrap());
    assert_eq!(store.live_facts_for_agent(None, None).unwrap().len(), 2);
    assert!(store.quarantined_facts(None).unwrap().is_empty());
    assert!(!store.promote_fact(shared[0].id).unwrap());
}

#[test]
fn forgets_facts_by_id_and_by_substring() {
    let store = store("facts-forget");
    let id = store
        .add_fact("user", None, "keyboard is Dvorak", None, None)
        .unwrap()
        .unwrap();
    store
        .add_fact("user", None, "editor is Helix", None, None)
        .unwrap();

    assert_eq!(store.forget_fact(&id.to_string()).unwrap(), 1);
    assert_eq!(store.forget_fact("Helix").unwrap(), 1);
    assert!(store.live_facts(None).unwrap().is_empty());
    assert_eq!(store.forget_fact("nothing matches this").unwrap(), 0);
}

#[test]
fn fts5_recall_is_available_and_finds_an_old_turn() {
    let store = store("recall-basic");
    // Oldest turn holds the distinctive phrase.
    store
        .add_interaction_for_chat(
            "conversation-recall",
            "where do we keep the raspberry pantry inventory sheet",
            "it's in the shared drive under ops/",
            "gemini",
            "test",
        )
        .unwrap();
    for n in 0..7 {
        store
            .add_interaction_for_chat(
                "conversation-recall",
                &format!("unrelated question number {n}"),
                &format!("unrelated answer {n}"),
                "gemini",
                "test",
            )
            .unwrap();
    }

    let hits = store
        .recall_interactions("conversation-recall", "pantry inventory", 3, 5)
        .unwrap();
    assert_eq!(hits.len(), 1, "expected exactly the matching old turn");
    assert!(hits[0].user_text.contains("raspberry pantry inventory"));
}

#[test]
fn fts5_recall_excludes_the_recent_window_and_junk_queries() {
    let store = store("recall-window");
    for n in 0..5 {
        store
            .add_interaction_for_chat(
                "c",
                &format!("deploy checklist step {n}"),
                &format!("done {n}"),
                "gemini",
                "test",
            )
            .unwrap();
    }
    // "deploy checklist" matches every row, but the 3 newest are excluded.
    let hits = store
        .recall_interactions("c", "deploy checklist", 3, 10)
        .unwrap();
    assert_eq!(hits.len(), 2);
    for hit in &hits {
        assert!(hit.user_text.ends_with("step 0") || hit.user_text.ends_with("step 1"));
    }

    // No token >= 3 chars -> empty, and crucially no error.
    assert!(
        store
            .recall_interactions("c", "?? a b !!", 0, 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn fts5_recall_matches_substrings_and_stays_within_its_chat() {
    let store = store("recall-substring");
    store
        .add_interaction_for_chat("chat-a", "the inventory count was off", "noted", "g", "t")
        .unwrap();
    store
        .add_interaction_for_chat("chat-b", "inventory reconciliation passed", "ok", "g", "t")
        .unwrap();

    // trigram tokenizer: a partial word still matches.
    let hits = store
        .recall_interactions("chat-a", "ventor", 0, 10)
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].chat_id, "chat-a");
    assert!(hits[0].user_text.contains("inventory"));
}

#[test]
fn fts5_index_shrinks_when_a_chat_is_deleted() {
    let path = test_path("recall-delete", "sqlite");
    let _ = std::fs::remove_file(&path);
    let store = MemoryStore::open(&path);
    store
        .add_interaction_for_chat("doomed", "sphinx of black quartz", "judge my vow", "g", "t")
        .unwrap();
    assert_eq!(
        store
            .recall_interactions("doomed", "quartz", 0, 10)
            .unwrap()
            .len(),
        1
    );
    store.delete_chat_session("doomed").unwrap();
    assert!(
        store
            .recall_interactions("doomed", "quartz", 0, 10)
            .unwrap()
            .is_empty(),
        "delete trigger should have removed the row from interaction_fts",
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn stores_lists_and_deletes_learned_skills() {
    let store = store("skills");
    store
        .add_learned_skill("guide", "/tmp/guide.md", "Use focused patches.")
        .unwrap();
    assert_eq!(store.learned_skills(10).unwrap()[0].name, "guide");
    assert_eq!(store.delete_learned_skill("guide").unwrap(), 1);
    assert!(store.learned_skills(10).unwrap().is_empty());
}

#[test]
fn does_not_create_empty_chat_session_until_first_message() {
    let store = store("no-empty-chat-session");
    let fresh_id = "conversation-fresh-draft";

    // 1. Reading interactions for an unstarted conversation must not create a chat session
    let interactions = store.recent_interactions_for_chat(fresh_id, 10).unwrap();
    assert!(interactions.is_empty());

    let sessions = store.list_chat_sessions().unwrap();
    assert!(
        !sessions.iter().any(|s| s.id == fresh_id),
        "Draft chat should not appear in list_chat_sessions before any messages are sent"
    );

    // 2. Only after saving the first message should the session be registered
    store
        .add_interaction_for_chat(
            fresh_id,
            "Hello Mint!",
            "Hi there!",
            "gemini",
            "gemini-flash",
        )
        .unwrap();

    let updated_sessions = store.list_chat_sessions().unwrap();
    let created = updated_sessions.iter().find(|s| s.id == fresh_id);
    assert!(
        created.is_some(),
        "Chat session must exist after first message"
    );
    assert_eq!(created.unwrap().title, "Hello Mint!");
}

#[test]
fn test_cli_sessions_separate_and_metadata() {
    let store = store("cli-sessions-separate");
    let session_id = store
        .create_cli_session(Some("/path/to/project"), Some("main"), Some("Rust"))
        .unwrap();

    assert!(session_id.starts_with("cli::"));

    // Add an interaction to auto-title it
    store
        .add_interaction_for_chat(
            &session_id,
            "Fix background job bug",
            "Bug fixed",
            "openai",
            "gpt-4",
        )
        .unwrap();

    let sessions = store.list_chat_sessions().unwrap();
    let session = sessions
        .iter()
        .find(|s| s.id == session_id)
        .expect("Session must exist");

    assert_eq!(session.title, "Fix background job bug");
    assert_eq!(session.kind, "cli");
    assert_eq!(session.workspace_path.as_deref(), Some("/path/to/project"));
    assert_eq!(session.git_branch.as_deref(), Some("main"));
    assert_eq!(session.main_language.as_deref(), Some("Rust"));
    assert_eq!(session.message_count, 1);
    assert!(session.total_bytes > 0);

    let preview = store.get_session_preview(&session_id, 5).unwrap();
    assert_eq!(preview.len(), 1);
    assert_eq!(preview[0].user_text, "Fix background job bug");
}

#[test]
fn repeated_activity_saves_keep_one_change_row_and_advance_the_cursor() {
    let path = test_path("change-log", "sqlite");
    let store = MemoryStore::open(&path);
    let id = store.start_turn("cli::log", "work").unwrap();
    let mut cursor = store.latest_conversation_sequence("cli::log").unwrap();
    for step in 0..50 {
        store
            .set_interaction_agent_activity_json(id, &format!("[{step}]"))
            .unwrap();
        let batch = store.conversation_changes("cli::log", cursor, 10).unwrap();
        assert_eq!(batch.changes.len(), 1);
        assert!(batch.cursor > cursor);
        cursor = batch.cursor;
    }
    let rows: i64 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row("SELECT count(*) FROM conversation_changes", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 1);
}
