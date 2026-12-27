//! Native event delivery for the shared approval lifecycle.
use mint_core::{AgentApproval, ApprovalOutcome, LiveEvent};
use tauri::{AppHandle, Emitter, Manager, ipc::Channel};

pub type ApprovalsState = mint_core::ApprovalRegistry;

pub(crate) fn callback(
    app: AppHandle,
    chat_id: String,
    root: std::path::PathBuf,
) -> impl FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send {
    move |approval| {
        let remember = mint_core::approval_policy::remember_option(approval, &root);
        let ask_reason = mint_core::approval_policy::ask_reason(approval, &root);
        app.state::<ApprovalsState>().request_blocking(|token| {
            app.emit(
                "tool-approval-requested",
                serde_json::json!({ "token": token, "approval": approval, "chatId": chat_id, "remember": remember, "askReason": ask_reason }),
            )
            .map_err(|error| error.to_string())
        })
    }
}

/// Live approvals travel with the session's own events, as on Web, so the surface knows
/// which request to withdraw when the tool is cancelled or the call ends.
pub(crate) fn live_callback(
    app: AppHandle,
    events: Channel<LiveEvent>,
) -> impl FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send {
    move |approval| {
        app.state::<ApprovalsState>().request_blocking(|token| {
            events
                .send(LiveEvent::ApprovalRequested {
                    token: token.to_owned(),
                    approval: approval.clone(),
                })
                .map_err(|error| error.to_string())
        })
    }
}
