//! Desktop Tauri IPC commands & live event forwarder for interactive/background subagents.

use mint_core::load_config;
use mint_core::swarm::{SUBAGENT_MANAGER, SubagentSessionDetail, SubagentSessionSnapshot};
use tauri::{AppHandle, Emitter};

#[tauri::command]
pub(crate) async fn subagents_list_live(
    chat_id: String,
) -> Result<Vec<SubagentSessionSnapshot>, String> {
    Ok(SUBAGENT_MANAGER.list_for_chat(&chat_id))
}

#[tauri::command]
pub(crate) async fn subagents_get_live(
    subagent_id: String,
) -> Result<Option<SubagentSessionDetail>, String> {
    Ok(SUBAGENT_MANAGER.get(&subagent_id))
}

#[tauri::command]
pub(crate) async fn subagents_stop_live(subagent_id: String) -> Result<bool, String> {
    Ok(SUBAGENT_MANAGER.stop(&subagent_id))
}

#[tauri::command]
pub(crate) async fn subagents_message_live(
    subagent_id: String,
    message: String,
    sender: Option<String>,
) -> Result<SubagentSessionSnapshot, String> {
    let config = load_config().map_err(|e| e.to_string())?;
    SUBAGENT_MANAGER.send_message(
        &subagent_id,
        sender.as_deref().unwrap_or("user"),
        &message,
        &config,
    )
}

/// Spawns one lightweight background forwarder that bridges `SUBAGENT_MANAGER`
/// live events (`Started`, `Progress`, `MessageAdded`, `StatusChanged`, `Completed`)
/// into Tauri's `"subagent-live-event"` event channel for the Desktop UI.
pub(crate) fn start_subagent_live_forwarder(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut rx = SUBAGENT_MANAGER.subscribe();
        loop {
            match rx.recv().await {
                Ok(event) => {
                    let _ = app.emit("subagent-live-event", &event);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}
