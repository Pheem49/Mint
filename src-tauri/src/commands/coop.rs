//! Desktop Tauri IPC adapters for the Co-op multi-agent workspace.

use std::path::PathBuf;
use std::sync::Arc;

use mint_core::coop::{
    CoopAgent, CoopAgentDraft, CoopEvent, CoopMessage, CoopRoom, CoopRoomDraft, CoopSession,
    CoopStore, CoopTurnRequest, coop_room_chat_id, run_coop_turn,
};
use mint_core::load_config;
use tauri::{AppHandle, Manager, ipc::Channel};

use super::approvals::ApprovalsState;

async fn with_coop_store<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(CoopStore) -> Result<T, String> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let store = CoopStore::open_default().map_err(|e| e.to_string())?;
        work(store)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn coop_list_agents() -> Result<Vec<CoopAgent>, String> {
    with_coop_store(|store| store.list_agents().map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn coop_save_agent(draft: CoopAgentDraft) -> Result<CoopAgent, String> {
    with_coop_store(move |store| store.save_agent(&draft).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn coop_delete_agent(agent_id: String) -> Result<bool, String> {
    with_coop_store(move |store| store.delete_agent(&agent_id).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn coop_import_subagent(
    name: String,
    workspace_path: Option<String>,
) -> Result<CoopAgent, String> {
    with_coop_store(move |store| {
        let ws = workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        store
            .import_subagent(&name, ws.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn coop_list_rooms() -> Result<Vec<CoopRoom>, String> {
    with_coop_store(|store| store.list_rooms().map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn coop_save_room(draft: CoopRoomDraft) -> Result<CoopRoom, String> {
    with_coop_store(move |store| store.save_room(&draft).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn coop_delete_room(room_id: String) -> Result<bool, String> {
    let _ = mint_core::cancel_agent(&coop_room_chat_id(&room_id));
    with_coop_store(move |store| store.delete_room(&room_id).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn coop_open_dm(
    agent_id: String,
    workspace_path: Option<String>,
) -> Result<CoopRoom, String> {
    with_coop_store(move |store| {
        store
            .get_or_create_dm_room(&agent_id, workspace_path.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn coop_list_sessions(room_id: String) -> Result<Vec<CoopSession>, String> {
    with_coop_store(move |store| {
        store
            .ensure_default_session(&room_id)
            .map_err(|e| e.to_string())?;
        store.list_sessions(&room_id).map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn coop_create_session(
    room_id: String,
    title: Option<String>,
) -> Result<CoopSession, String> {
    with_coop_store(move |store| {
        store
            .create_session(&room_id, title.as_deref())
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn coop_rename_session(
    session_id: String,
    title: String,
) -> Result<CoopSession, String> {
    with_coop_store(move |store| {
        store
            .rename_session(&session_id, &title)
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn coop_delete_session(session_id: String) -> Result<bool, String> {
    with_coop_store(move |store| store.delete_session(&session_id).map_err(|e| e.to_string())).await
}

#[tauri::command]
pub(crate) async fn coop_list_messages(
    room_id: String,
    session_id: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<CoopMessage>, String> {
    with_coop_store(move |store| {
        store
            .list_messages_for_session(&room_id, session_id.as_deref(), limit.unwrap_or(100))
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
pub(crate) async fn coop_stream_message(
    app: AppHandle,
    request: CoopTurnRequest,
    on_event: Channel<CoopEvent>,
) -> Result<String, String> {
    let config = load_config().map_err(|e| e.to_string())?;
    let store = CoopStore::open_default().map_err(|e| e.to_string())?;
    let room_id = request.room_id.clone();

    let emit_channel = on_event.clone();
    let emit = Arc::new(move |event: CoopEvent| {
        let _ = emit_channel.send(event);
    });

    let approve_app = app.clone();
    let approve_emit = emit.clone();
    let approve_room = room_id.clone();
    let approve_root =
        mint_core::coop::coop_workspace_root(&store, &room_id, request.workspace_path.as_deref());
    let policy = mint_core::approval_policy::ApprovalPolicy::new(
        &config,
        &approve_root,
        &coop_room_chat_id(&room_id),
    );
    let approve = Arc::new(
        move |agent: &CoopAgent,
              run_id: &str,
              approval: &mint_core::orchestration::AgentApproval| {
            let emit_ref = approve_emit.clone();
            let room_copy = approve_room.clone();
            let agent_id = agent.id.clone();
            let agent_name = agent.name.clone();
            let run_copy = run_id.to_string();
            let approval_copy = approval.clone();
            let remember = mint_core::approval_policy::remember_option(approval, &approve_root);
            let ask_reason = mint_core::approval_policy::ask_reason(approval, &approve_root);
            mint_core::approval_policy::answer(Some(&policy), approval, |_| {
                approve_app
                    .state::<ApprovalsState>()
                    .request_blocking(move |token| {
                        emit_ref(CoopEvent::ApprovalRequested {
                            run_id: run_copy,
                            room_id: room_copy,
                            agent_id,
                            agent_name,
                            token: token.to_string(),
                            approval: approval_copy,
                            remember,
                            ask_reason,
                        });
                        Ok(())
                    })
            })
        },
    );

    run_coop_turn(&config, &store, request, approve, emit).await
}

#[tauri::command]
pub(crate) async fn coop_cancel_run(room_id: String) -> Result<bool, String> {
    Ok(mint_core::cancel_agent(&coop_room_chat_id(&room_id)))
}
