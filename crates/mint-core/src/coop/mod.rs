//! Co-op — persistent multi-agent channels, 1-on-1 agent DMs, and parallel
//! team orchestration shared across CLI Full-Screen TUI, Desktop UI, and Web UI.

pub mod runtime;
pub mod schema;
pub mod store;
pub mod types;

pub use runtime::{
    DelegateStreamFilter, MentionTarget, PlannedAssignment, config_for_agent, coop_room_chat_id,
    coop_workspace_root, extract_lead_delegations, parse_assignments_json, parse_mentions,
    run_coop_turn, workspace_write_semaphore,
};
pub use schema::{default_read_only_tools, provider_identity};
pub use store::{CoopStore, dm_room_id_for_agent};
pub use types::{
    CoopAgent, CoopAgentDraft, CoopDelegationTask, CoopEvent, CoopMessage, CoopRoom, CoopRoomDraft,
    CoopRoomKind, CoopRoutingMode, CoopRunStatus, CoopSenderKind, CoopSession, CoopTurnRequest,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MemoryStore;

    fn temp_store(tag: &str) -> CoopStore {
        let path = std::env::temp_dir().join(format!(
            "mint-coop-test-{tag}-{}.sqlite",
            uuid::Uuid::new_v4().simple()
        ));
        let memory = MemoryStore::open(&path);
        CoopStore::new(memory)
    }

    #[test]
    fn seeds_default_roster_and_general_room_idempotently() {
        let store = temp_store("seed");
        let agents = store.list_agents().expect("list seeded agents");
        assert_eq!(agents.len(), 4);
        assert!(
            agents
                .iter()
                .any(|a| a.handle == "gemini" && a.name == "Gemini")
        );
        assert!(
            agents
                .iter()
                .any(|a| a.handle == "claude" && a.name == "Claude")
        );
        assert!(
            agents
                .iter()
                .any(|a| a.handle == "openai" && a.name == "OpenAI")
        );
        assert!(
            agents
                .iter()
                .any(|a| a.handle == "opencode" && a.name == "OpenCode")
        );

        let rooms = store.list_rooms().expect("list seeded rooms");
        assert_eq!(rooms.len(), 1);
        assert_eq!(rooms[0].name, "general");
        assert_eq!(rooms[0].routing_mode, CoopRoutingMode::Lead);
        assert_eq!(rooms[0].member_agent_ids.len(), 4);
    }

    #[test]
    fn supports_agent_room_dm_crud_and_excludes_coop_from_chat_sessions() {
        let store = temp_store("crud");
        let created = store
            .save_agent(&CoopAgentDraft {
                id: None,
                handle: "Nova Designer".into(),
                name: "Nova".into(),
                role: "Design".into(),
                color: Some("#f43f5e".into()),
                avatar: Some("★".into()),
                provider: Some("gemini".into()),
                model: Some("gemini-4-neon".into()),
                system_prompt: "Review UI ergonomics.".into(),
                tools: None,
                source_subagent: None,
            })
            .expect("save agent");
        assert_eq!(created.handle, "nova-designer");

        let room = store
            .save_room(&CoopRoomDraft {
                id: None,
                name: "launch".into(),
                topic: Some("Friday launch".into()),
                workspace_path: Some("/tmp".into()),
                routing_mode: Some(CoopRoutingMode::Broadcast),
                lead_agent_id: Some(created.id.clone()),
                member_agent_ids: vec![created.id.clone(), "agent-claude".into()],
                folder_name: Some("Launch".into()),
            })
            .expect("save room");
        assert_eq!(room.routing_mode, CoopRoutingMode::Broadcast);
        assert_eq!(room.member_agent_ids.len(), 2);

        let dm = store
            .get_or_create_dm_room(&created.id, Some("/tmp"))
            .expect("open dm");
        assert_eq!(dm.kind, CoopRoomKind::Dm);
        assert_eq!(dm.member_agent_ids, vec![created.id.clone()]);

        // Simulate an internal Co-op TurnLease chat_session row and verify list_chat_sessions hides it.
        let _ = store.memory().set_chat_session_workspace(
            "coop::room-general::subagent::agent-claude::run-1",
            Some("/tmp"),
        );
        let sessions = store
            .memory()
            .list_chat_sessions()
            .expect("list chat sessions");
        assert!(
            sessions.iter().all(|s| !s.id.starts_with("coop::")),
            "internal Co-op session rows must never leak into standard chat sessions"
        );
    }

    #[test]
    fn parses_mentions_and_all_override() {
        let store = temp_store("mentions");
        let members = store.list_agents().expect("members");

        assert_eq!(
            parse_mentions("Hey @Claude and @openai, please check this!", &members),
            MentionTarget::Handles(vec!["claude".into(), "openai".into()])
        );
        assert_eq!(
            parse_mentions("@all give me status updates", &members),
            MentionTarget::All
        );
        assert_eq!(
            parse_mentions("@claude @all check this together", &members),
            MentionTarget::All
        );
        assert_eq!(
            parse_mentions("No tags here or @unknown-handle", &members),
            MentionTarget::None
        );
    }

    #[test]
    fn starter_read_only_agents_stay_off_write_lane_and_legacy_fetch_url_is_cleaned() {
        let path = std::env::temp_dir().join(format!(
            "mint-coop-test-readonly-{}.sqlite",
            uuid::Uuid::new_v4().simple()
        ));
        let memory = MemoryStore::open(&path);
        let store = CoopStore::new(memory.clone());
        let agents = store.list_agents().expect("agents");

        let openai = agents
            .iter()
            .find(|a| a.handle == "openai")
            .expect("openai");
        let opencode = agents
            .iter()
            .find(|a| a.handle == "opencode")
            .expect("opencode");
        let claude = agents
            .iter()
            .find(|a| a.handle == "claude")
            .expect("claude");
        let gemini = agents
            .iter()
            .find(|a| a.handle == "gemini")
            .expect("gemini");

        assert!(
            !crate::swarm::AgentPermissions::from_tools(openai.tools.as_deref()).is_write_capable(),
            "OpenAI research starter must be read-only so it runs in parallel"
        );
        assert!(
            !crate::swarm::AgentPermissions::from_tools(opencode.tools.as_deref())
                .is_write_capable(),
            "OpenCode QA starter must be read-only so it runs in parallel"
        );
        assert!(
            crate::swarm::AgentPermissions::from_tools(claude.tools.as_deref()).is_write_capable()
        );
        assert!(
            crate::swarm::AgentPermissions::from_tools(gemini.tools.as_deref()).is_write_capable()
        );

        // Simulate a legacy DB containing "fetch_url" and re-run schema::initialize.
        {
            let conn = memory.connection().expect("conn");
            conn.execute(
                "UPDATE coop_agents SET tools_json = '[\"read_file\",\"web_search\",\"fetch_url\"]' WHERE id = 'agent-openai'",
                [],
            )
            .expect("inject legacy fetch_url");
            schema::initialize(&conn).expect("re-init schema");
        }
        let healed = store
            .get_agent("agent-openai")
            .expect("get")
            .expect("openai");
        assert!(
            !crate::swarm::AgentPermissions::from_tools(healed.tools.as_deref()).is_write_capable(),
            "legacy fetch_url must be removed on schema init"
        );
    }

    #[test]
    fn migrates_legacy_starter_agents_to_provider_identities() {
        let path = std::env::temp_dir().join(format!(
            "mint-coop-test-migrate-{}.sqlite",
            uuid::Uuid::new_v4().simple()
        ));
        let memory = MemoryStore::open(&path);
        let store = CoopStore::new(memory.clone());
        {
            let conn = memory.connection().expect("conn");
            conn.execute_batch(
                "DELETE FROM coop_agents;
                 DELETE FROM user_profile WHERE key = 'coop_provider_identity_migrated_v1';
                 INSERT INTO coop_agents (id, handle, name, role, color, avatar, system_prompt)
                 VALUES
                   ('agent-atlas', 'atlas', 'Atlas', 'Team lead', '#f59e0b', '◆', 'You are Atlas, the Team Lead in this Co-op workspace.'),
                   ('agent-forge', 'forge', 'Forge', 'Builder', '#10b981', '■', 'You are Forge, the Builder in this Co-op workspace.');
                 INSERT OR REPLACE INTO coop_rooms (id, kind, name, topic, routing_mode)
                 VALUES ('dm-agent-atlas', 'dm', 'Atlas', 'Team lead', 'lead');",
            )
            .expect("seed legacy rows");
            schema::initialize(&conn).expect("run migration");
        }

        let atlas = store
            .get_agent("agent-atlas")
            .expect("get")
            .expect("migrated gemini");
        assert_eq!(atlas.handle, "gemini");
        assert_eq!(atlas.name, "Gemini");
        assert_eq!(atlas.provider.as_deref(), Some("gemini"));
        assert!(atlas.system_prompt.starts_with("You are Gemini,"));

        let forge = store
            .get_agent("agent-forge")
            .expect("get")
            .expect("migrated claude");
        assert_eq!(forge.handle, "claude");
        assert_eq!(forge.name, "Claude");
        assert_eq!(forge.provider.as_deref(), Some("anthropic"));

        let dm = store
            .get_room("dm-agent-atlas")
            .expect("get dm")
            .expect("dm exists");
        assert_eq!(dm.name, "Gemini");
    }

    #[test]
    fn delegate_stream_filter_suppresses_token_split_tags() {
        let mut filter = DelegateStreamFilter::default();
        let chunks = [
            "Plan: ",
            "splitting work now.\n\n<coo",
            "p_dele",
            "gate>[{\"agent\":\"forge\",\"task\":\"code\"}]",
            "</coop_delegate>",
        ];
        let mut emitted = String::new();
        for c in chunks {
            emitted.push_str(&filter.push(c));
        }
        emitted.push_str(&filter.finish());
        assert_eq!(emitted, "Plan: splitting work now.\n\n");

        // Regular angle brackets without `<coop_delegate>` are flushed cleanly.
        let mut plain = DelegateStreamFilter::default();
        let mut plain_out = String::new();
        plain_out.push_str(&plain.push("Use <div"));
        plain_out.push_str(&plain.push("> ok"));
        plain_out.push_str(&plain.finish());
        assert_eq!(plain_out, "Use <div> ok");
    }

    #[tokio::test]
    async fn write_lane_semaphore_serializes_same_workspace_and_cancel_is_detected_in_scope() {
        let dir = std::env::temp_dir();
        let sem = workspace_write_semaphore(&dir);
        let permit = sem.clone().try_acquire_owned().expect("first permit");
        assert!(
            sem.clone().try_acquire_owned().is_err(),
            "second write-capable agent on the same workspace must wait"
        );
        drop(permit);
        assert!(sem.try_acquire_owned().is_ok());

        let chat = coop_room_chat_id(&format!("cancel-test-{}", uuid::Uuid::new_v4().simple()));
        let was_cancelled = crate::orchestration::run_control::scope(&chat, async {
            assert!(crate::cancel_agent(&chat));
            crate::orchestration::run_control::cancelled()
        })
        .await;
        assert!(was_cancelled);
    }

    #[test]
    fn extracts_lead_delegations_and_strips_control_block() {
        let raw = "Got it. I will split the work across the team.\n\n<coop_delegate>[{\"agent\":\"@Forge\",\"task\":\"Implement API\"},{\"agent\":\"scout\",\"task\":\"Audit docs\"}]</coop_delegate>";
        let (visible, tasks) = extract_lead_delegations(raw);
        assert_eq!(visible, "Got it. I will split the work across the team.");
        assert_eq!(
            tasks,
            vec![
                PlannedAssignment {
                    agent: "forge".into(),
                    task: "Implement API".into(),
                },
                PlannedAssignment {
                    agent: "scout".into(),
                    task: "Audit docs".into(),
                },
            ]
        );
    }

    #[test]
    fn parses_fenced_and_object_wrapped_router_json() {
        let fenced = "```json\n{\"assignments\":[{\"agent\":\"Pulse\",\"task\":\"Check regressions\"}]}\n```";
        assert_eq!(
            parse_assignments_json(fenced),
            vec![PlannedAssignment {
                agent: "pulse".into(),
                task: "Check regressions".into(),
            }]
        );
    }

    #[test]
    fn imports_builtin_subagent_into_coop_roster() {
        let store = temp_store("import");
        let imported = store
            .import_subagent("explorer", None)
            .expect("import builtin explorer");
        assert_eq!(imported.source_subagent.as_deref(), Some("explorer"));
        assert!(imported.tools.is_some());
    }

    #[test]
    fn isolates_room_sessions_auto_titles_and_supports_crud() {
        let store = temp_store("sessions");
        let rooms = store.list_rooms().expect("rooms");
        let room_id = &rooms[0].id;

        // First session starts as "New session" and auto-titles on first user message (stripping leading @handle).
        let s1 = store
            .ensure_default_session(room_id)
            .expect("default session");
        assert_eq!(s1.title, "New session");
        store
            .insert_user_message_in_session(
                room_id,
                &s1.id,
                "run-1",
                "@claude Fix OAuth token refresh",
            )
            .expect("insert msg in s1");
        let s1_after = store.get_session(&s1.id).expect("get s1").unwrap();
        assert_eq!(s1_after.title, "Fix OAuth token refresh");
        assert_eq!(s1_after.message_count, 1);

        // Creating a second session gives a completely clean slate with zero bleed from s1.
        let s2 = store.create_session(room_id, None).expect("create s2");
        assert_eq!(s2.title, "New session");
        let s2_msgs = store
            .list_messages_for_session(room_id, Some(&s2.id), 50)
            .expect("s2 msgs");
        assert!(s2_msgs.is_empty());

        store
            .insert_user_message_in_session(room_id, &s2.id, "run-2", "Design settings panel")
            .expect("insert msg in s2");
        let s1_msgs = store
            .list_messages_for_session(room_id, Some(&s1.id), 50)
            .expect("s1 msgs");
        let s2_msgs = store
            .list_messages_for_session(room_id, Some(&s2.id), 50)
            .expect("s2 msgs");
        assert_eq!(s1_msgs.len(), 1);
        assert_eq!(s1_msgs[0].content, "@claude Fix OAuth token refresh");
        assert_eq!(s2_msgs.len(), 1);
        assert_eq!(s2_msgs[0].content, "Design settings panel");

        // Rename & delete work cleanly.
        let renamed = store.rename_session(&s2.id, "Settings UX").expect("rename");
        assert_eq!(renamed.title, "Settings UX");
        assert!(store.delete_session(&s2.id).expect("delete s2"));
        let remaining = store.list_sessions(room_id).expect("list sessions");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, s1.id);

        // Creating or ensuring a session for a nonexistent room must fail instead of inserting orphans.
        assert!(store.create_session("room-does-not-exist", None).is_err());
        assert!(store.ensure_default_session("room-does-not-exist").is_err());

        // Deleting an agent also removes its DM room's sessions.
        let agents = store.list_agents().expect("agents");
        let agent_id = agents[0].id.clone();
        let dm = store
            .get_or_create_dm_room(&agent_id, None)
            .expect("dm room");
        let dm_sess = store.ensure_default_session(&dm.id).expect("dm session");
        assert!(store.delete_agent(&agent_id).expect("delete agent"));
        assert!(
            store
                .get_session(&dm_sess.id)
                .expect("check dm session")
                .is_none()
        );
        assert!(store.list_sessions(&dm.id).expect("dm sessions").is_empty());
    }
}
