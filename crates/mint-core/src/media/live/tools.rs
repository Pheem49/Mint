//! Runs a Live conversation's tools beside it, so the user can keep talking, interrupt,
//! or change course while a tool works or waits for approval.
//!
//! Tools run one at a time in the order they were requested, on a task of their own:
//! approvals block the task that asks for them.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::{ApprovalCallback, LiveContext, LiveEvent, mcp};
use crate::integrations::mcp_result::{ToolOutcome, ToolStatus};
use crate::orchestration::{
    AgentApproval, ApprovalOutcome, MCP_ALLOW_ALL_SENTINEL, execute_tool_outcome_from_json,
    model_tool_result, run_control,
};

#[derive(Debug, Clone)]
pub(super) struct ToolCall {
    /// The service's id for this call; may be empty.
    pub id: String,
    /// The function name the service used, which can differ from `action`.
    pub name: String,
    pub action: String,
    pub input: Value,
    /// Which connection asked; ids mean nothing on a later one.
    pub connection: u64,
}

/// What a finished tool tells the model.
#[derive(Debug)]
pub(super) struct ToolResult {
    pub text: String,
    pub image: Option<LiveImage>,
}

#[derive(Debug)]
pub(super) struct LiveImage {
    pub mime_type: String,
    /// Base64.
    pub data: String,
}

#[derive(Debug)]
pub(super) struct FinishedTool {
    pub call: ToolCall,
    /// `None` when the call was cancelled.
    pub outcome: Option<Result<ToolResult, String>>,
    key: u64,
}

struct QueuedTool {
    key: u64,
    call: ToolCall,
    cancellation: CancellationToken,
}

pub(super) struct LiveTools {
    queue: mpsc::UnboundedSender<QueuedTool>,
    finished: mpsc::UnboundedReceiver<FinishedTool>,
    pending: HashMap<u64, (String, CancellationToken)>,
    next_key: u64,
    session: CancellationToken,
}

impl Drop for LiveTools {
    fn drop(&mut self) {
        for (_, cancellation) in self.pending.values() {
            cancellation.cancel();
        }
    }
}

impl LiveTools {
    /// Must be called inside the session's run scope, whose cancellation tools inherit.
    pub(super) fn spawn(context: Arc<LiveContext>, mut approve_cb: ApprovalCallback) -> Self {
        let (queue, mut queued) = mpsc::unbounded_channel::<QueuedTool>();
        let (finished_tx, finished) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut readable_servers = HashSet::new();
            while let Some(QueuedTool {
                key,
                call,
                cancellation,
            }) = queued.recv().await
            {
                let outcome = run_tool(
                    &context,
                    &call,
                    cancellation,
                    &mut approve_cb,
                    &mut readable_servers,
                )
                .await;
                if finished_tx
                    .send(FinishedTool { call, outcome, key })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            queue,
            finished,
            pending: HashMap::new(),
            next_key: 0,
            session: run_control::token().unwrap_or_default(),
        }
    }

    pub(super) fn start(&mut self, call: ToolCall) {
        let key = self.next_key;
        self.next_key += 1;
        let cancellation = self.session.child_token();
        self.pending
            .insert(key, (call.id.clone(), cancellation.clone()));
        let _ = self.queue.send(QueuedTool {
            key,
            call,
            cancellation,
        });
    }

    pub(super) fn cancel(&self, id: &str) {
        for (call_id, cancellation) in self.pending.values() {
            if call_id == id {
                cancellation.cancel();
            }
        }
    }

    pub(super) fn is_idle(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) async fn next_finished(&mut self) -> Option<FinishedTool> {
        let finished = self.finished.recv().await?;
        self.pending.remove(&finished.key);
        Some(finished)
    }
}

async fn run_tool(
    context: &LiveContext,
    call: &ToolCall,
    cancellation: CancellationToken,
    approve_cb: &mut ApprovalCallback,
    readable_servers: &mut HashSet<String>,
) -> Option<Result<ToolResult, String>> {
    let status = |result: Option<String>, error: Option<String>, cancelled| LiveEvent::ToolStatus {
        action: call.action.clone(),
        input: call.input.clone(),
        result,
        error,
        cancelled,
    };
    if cancellation.is_cancelled() {
        context.emit(status(None, None, true));
        return None;
    }
    context.emit(LiveEvent::ToolStarted {
        action: call.action.clone(),
        input: call.input.clone(),
    });
    let call_id = if call.id.is_empty() {
        uuid::Uuid::new_v4().to_string()
    } else {
        call.id.clone()
    };
    // Reading a server's tools is asked once per call, as in chat; it never allows using them.
    let reading_tools = call.action == "mcp_list_tools";
    let mut approve = |approval: &AgentApproval| {
        let AgentApproval::McpTool { server, .. } = approval else {
            return approve_cb(approval);
        };
        if reading_tools && readable_servers.contains(server) {
            return Ok(ApprovalOutcome::Approved);
        }
        let answer = approve_cb(approval)?;
        let approved = match &answer {
            ApprovalOutcome::Approved => true,
            ApprovalOutcome::Intercepted(answer) => answer == MCP_ALLOW_ALL_SENTINEL,
            ApprovalOutcome::Denied => false,
        };
        if reading_tools && approved {
            readable_servers.insert(server.clone());
        }
        Ok(answer)
    };
    let started = Instant::now();
    let run = run_control::scope_with_token(
        &context.chat_id,
        // The scope cancels its token when it ends, which must not look like a withdrawal.
        cancellation.child_token(),
        execute_tool_outcome_from_json(
            &context.workspace_root,
            &context.config,
            &call.action,
            call.input.clone(),
            &context.chat_id,
            &call_id,
            &mut approve,
        ),
    );
    let outcome = tokio::select! {
        biased;
        _ = cancellation.cancelled() => None,
        result = run => Some(result.map_err(|error| error.to_string())),
    }
    // An approval released by the cancellation finishes the run as "denied".
    .filter(|_| !cancellation.is_cancelled());
    let mut artifacts = (Vec::new(), Vec::new());
    let outcome = match outcome {
        Some(Ok(mut result)) => {
            artifacts = (
                std::mem::take(&mut result.artifacts),
                std::mem::take(&mut result.warnings),
            );
            Some(tool_result(context, call, result).await)
        }
        Some(Err(error)) => Some(Err(error)),
        None => None,
    };

    let (summary, is_error) = match &outcome {
        Some(Ok(result)) => (result.text.as_str(), false),
        Some(Err(error)) => (error.as_str(), true),
        None => ("Cancelled", true),
    };
    if let Ok(mut turn) = context.turn.lock() {
        turn.record_tool_call(
            Some(call_id.clone()),
            &call.action,
            call.input.clone(),
            summary,
            Some(started.elapsed().as_millis() as u64),
            is_error,
        );
        turn.record_artifacts(&call_id, artifacts.0, artifacts.1);
    }
    context.emit(match &outcome {
        Some(Ok(result)) => status(Some(result.text.clone()), None, false),
        Some(Err(error)) => status(None, Some(error.clone()), false),
        None => status(None, None, true),
    });
    outcome
}

/// Fits a tool's outcome to a spoken conversation, where the model waits for every byte.
async fn tool_result(
    context: &LiveContext,
    call: &ToolCall,
    outcome: ToolOutcome,
) -> Result<ToolResult, String> {
    let ToolOutcome {
        mut text,
        status,
        mut images,
        ..
    } = outcome;
    if text.starts_with("data:image/") {
        images.push(std::mem::replace(&mut text, "Image created.".into()));
    }
    let failed = matches!(
        status,
        ToolStatus::Failed | ToolStatus::TimedOut | ToolStatus::Cancelled
    );
    if call.action == "mcp_list_tools" && !failed {
        text = mcp::describe_tools(&text, call.input["tool"].as_str().unwrap_or_default())?;
    } else {
        text = model_tool_result(Some(&context.workspace_root), &call.action, &text);
    }
    let count = images.len();
    let mut image = None;
    if let Some(latest) = images.pop() {
        let prepared = tokio::task::spawn_blocking(move || prepare_image(&latest))
            .await
            .unwrap_or_else(|error| Err(error.to_string()));
        match prepared {
            Ok((ready, note)) => {
                if count > 1 {
                    text.push_str(&format!("\nOnly the last of {count} images is shown."));
                }
                text.push_str(&note);
                image = Some(ready);
            }
            Err(error) => text.push_str(&format!(
                "\nThe image could not be shown to you ({error}); do not claim to have seen it."
            )),
        }
    }
    if failed && image.is_none() {
        return Err(text);
    }
    Ok(ToolResult { text, image })
}

/// Sizes an image for the model and describes how it was shown.
fn prepare_image(data_uri: &str) -> Result<(LiveImage, String), String> {
    use crate::media::tool_images;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    fn split(uri: &str) -> Result<(&str, &str), String> {
        uri.strip_prefix("data:")
            .and_then(|uri| uri.split_once(";base64,"))
            .ok_or_else(|| "unreadable image".to_string())
    }
    let (mime, data) = split(data_uri)?;
    if !matches!(mime, "image/png" | "image/jpeg") {
        return Err(format!("{mime} is not supported in Live"));
    }
    let bytes = STANDARD.decode(data).map_err(|error| error.to_string())?;
    let prepared = tool_images::prepare(&bytes, mime)?;
    let (mime, data) = split(&prepared.data_uri)?;
    let mut note = format!(
        "\nThe image ({} x {} pixels) was sent to you as the latest video frame.",
        prepared.width, prepared.height
    );
    if prepared.reduced {
        note.push_str(" The frame is scaled down; give coordinates in the original pixels.");
    }
    let image = LiveImage {
        mime_type: mime.into(),
        data: data.into(),
    };
    Ok((image, note))
}
