//! Co-op — persistent multi-agent channels, 1-on-1 agent DMs, and parallel
//! team orchestration shared across CLI Full-Screen TUI, Desktop UI, and Web UI.

pub mod runtime;
pub mod schema;
pub mod store;
pub mod types;

pub use runtime::{
    DelegateStreamFilter, MentionTarget, PlannedAssignment, coop_room_chat_id,
    extract_lead_delegations, parse_assignments_json, parse_mentions, run_coop_turn,
    workspace_write_semaphore,
};
pub use schema::default_read_only_tools;
pub use store::{CoopStore, dm_room_id_for_agent};
pub use types::{
    CoopAgent, CoopAgentDraft, CoopDelegationTask, CoopEvent, CoopMessage, CoopRoom,
    CoopRoomDraft, CoopRoomKind, CoopRoutingMode, CoopRunStatus, CoopSenderKind, CoopTurnRequest,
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
        assert!(agents.iter().any(|a| a.handle == "atlas"));
        assert!(agents.iter().any(|a| a.handle == "forge"));
        assert!(agents.iter().any(|a| a.handle == "scout"));
        assert!(agents.iter().any(|a| a.handle == "pulse"));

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
                member_agent_ids: vec![created.id.clone(), "agent-forge".into()],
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
        let _ = store
            .memory()
            .set_chat_session_workspace("coop::room-general::subagent::agent-forge::run-1", Some("/tmp"));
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
            parse_mentions("Hey @Forge and @scout, please check this!", &members),
            MentionTarget::Handles(vec!["forge".into(), "scout".into()])
        );
        assert_eq!(
            parse_mentions("@all give me status updates", &members),
            MentionTarget::All
        );
        assert_eq!(
            parse_mentions("@forge @all check this together", &members),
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

        let scout = agents.iter().find(|a| a.handle == "scout").expect("scout");
        let pulse = agents.iter().find(|a| a.handle == "pulse").expect("pulse");
        let forge = agents.iter().find(|a| a.handle == "forge").expect("forge");
        let atlas = agents.iter().find(|a| a.handle == "atlas").expect("atlas");

        assert!(
            !crate::swarm::AgentPermissions::from_tools(scout.tools.as_deref()).is_write_capable(),
            "Scout must be read-only so it runs in parallel"
        );
        assert!(
            !crate::swarm::AgentPermissions::from_tools(pulse.tools.as_deref()).is_write_capable(),
            "Pulse must be read-only so it runs in parallel"
        );
        assert!(
            crate::swarm::AgentPermissions::from_tools(forge.tools.as_deref()).is_write_capable()
        );
        assert!(
            crate::swarm::AgentPermissions::from_tools(atlas.tools.as_deref()).is_write_capable()
        );

        // Simulate a legacy DB containing "fetch_url" and re-run schema::initialize.
        {
            let conn = memory.connection().expect("conn");
            conn.execute(
                "UPDATE coop_agents SET tools_json = '[\"read_file\",\"web_search\",\"fetch_url\"]' WHERE id = 'agent-scout'",
                [],
            )
            .expect("inject legacy fetch_url");
            schema::initialize(&conn).expect("re-init schema");
        }
        let healed = store.get_agent("agent-scout").expect("get").expect("scout");
        assert!(
            !crate::swarm::AgentPermissions::from_tools(healed.tools.as_deref()).is_write_capable(),
            "legacy fetch_url must be removed on schema init"
        );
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
}
