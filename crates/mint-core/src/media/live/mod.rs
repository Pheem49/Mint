//! Live: a realtime conversation with Mint, independent of who powers it.
//!
//! This module owns what every Live mode shares: the session lifecycle, the events a
//! surface receives, tool execution with approvals ([`tools`]), and saving turns to
//! memory ([`turn`]). A mode only translates between its transport and these pieces.
//!
//! To add a mode, give [`LiveMode`] a variant and run its engine from
//! [`start_live_session`]. [`LiveMode::ComputerControl`] is reserved and has no engine:
//! starting it fails, and surfaces do not offer it.

pub mod gemini;
mod mcp;
mod tools;
mod turn;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::MintConfig;
use crate::orchestration::{AgentApproval, ApprovalOutcome};
use tools::LiveTools;
use turn::LiveTurnAccumulator;

/// How a Live session is powered. The names are part of the IPC and HTTP contract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveMode {
    /// Realtime voice through Google's Gemini Live API.
    #[default]
    GeminiLive,
    /// Reserved: see and operate the user's screen in real time. Not implemented.
    ComputerControl,
}

impl LiveMode {
    /// Reads a mode sent by a surface. A missing value means Gemini Live, which is all
    /// that callers could start before modes existed.
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        match value.map(str::trim).filter(|value| !value.is_empty()) {
            None => Ok(Self::default()),
            Some(name) => serde_json::from_value(Value::String(name.to_string()))
                .map_err(|_| format!("Unknown Live mode: {name}")),
        }
    }

    pub fn is_available(self) -> bool {
        matches!(self, Self::GeminiLive)
    }
}

/// Events streamed to the surface for the lifetime of a Live session.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum LiveEvent {
    /// The service accepted the session and is listening. Sent again after `Reconnecting`.
    Ready,
    /// The connection is being replaced; the conversation continues after `Ready`.
    Reconnecting,
    /// Base64 PCM16 (24kHz, mono) audio of the spoken reply.
    AudioChunk {
        data: String,
    },
    /// A transcript fragment, a few words long. Fragments of one role accumulate until
    /// `TurnComplete` or `Interrupted`.
    Transcript {
        role: String,
        text: String,
    },
    /// The current turn finished; the next `Transcript` starts a new line.
    TurnComplete,
    /// The user spoke over the reply; queued playback must stop immediately.
    Interrupted,
    /// A tool began running. The conversation stays open meanwhile.
    ToolStarted {
        action: String,
        input: Value,
    },
    /// A tool finished, failed, or was cancelled because the user changed course.
    ToolStatus {
        action: String,
        input: Value,
        result: Option<String>,
        error: Option<String>,
        cancelled: bool,
    },
    /// Approval request for surfaces whose approvals travel over the Live stream (Web).
    ApprovalRequested {
        token: String,
        approval: AgentApproval,
    },
    Error {
        message: String,
    },
    Closed,
}

type EventSink = Arc<dyn Fn(LiveEvent) + Send + Sync>;
type ApprovalCallback = Box<dyn FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send>;

/// What a mode's engine needs to hold a conversation.
struct LiveContext {
    config: MintConfig,
    workspace_root: PathBuf,
    chat_id: String,
    turn: Arc<Mutex<LiveTurnAccumulator>>,
    events: EventSink,
}

impl LiveContext {
    fn emit(&self, event: LiveEvent) {
        (self.events)(event);
    }
}

/// Feeds a running session. Dropping it ends the session.
pub struct LiveSessionHandle {
    audio_tx: mpsc::UnboundedSender<Vec<u8>>,
    cancellation: CancellationToken,
}

impl Drop for LiveSessionHandle {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

impl LiveSessionHandle {
    /// Pushes a chunk of raw PCM16 (16kHz, mono) microphone audio.
    pub fn push_audio(&self, pcm: Vec<u8>) -> Result<(), String> {
        self.audio_tx
            .send(pcm)
            .map_err(|_| "Live session is no longer running".to_string())
    }
}

/// Starts a Live session in the background. Events arrive through `on_event` until a
/// final `Closed`, possibly preceded by `Error`. Fails when `mode` has no engine.
pub fn start_live_session<Approve, Event>(
    mode: LiveMode,
    config: MintConfig,
    workspace_root: PathBuf,
    chat_id: String,
    approve_cb: Approve,
    on_event: Event,
) -> Result<LiveSessionHandle, String>
where
    Approve: FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send + 'static,
    Event: Fn(LiveEvent) + Send + Sync + 'static,
{
    match mode {
        LiveMode::GeminiLive => Ok(start_gemini(
            gemini::LIVE_WS_URL,
            config,
            workspace_root,
            chat_id,
            approve_cb,
            on_event,
        )),
        LiveMode::ComputerControl => Err("Live computer control is not available yet".into()),
    }
}

/// Gemini Live against another server, so tests can play Google's side.
#[doc(hidden)]
pub fn start_gemini<Approve, Event>(
    endpoint: &str,
    config: MintConfig,
    workspace_root: PathBuf,
    chat_id: String,
    approve_cb: Approve,
    on_event: Event,
) -> LiveSessionHandle
where
    Approve: FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send + 'static,
    Event: Fn(LiveEvent) + Send + Sync + 'static,
{
    let (audio_tx, audio_rx) = mpsc::unbounded_channel();
    let endpoint = endpoint.to_string();
    let events: EventSink = Arc::new(on_event);
    let turn = Arc::new(Mutex::new(LiveTurnAccumulator::default()));
    let context = Arc::new(LiveContext {
        config,
        workspace_root,
        chat_id: chat_id.clone(),
        turn,
        events,
    });
    let session = Arc::clone(&context);
    spawn_cancellable_live_session(
        chat_id,
        audio_tx,
        async move {
            // Created here so tools inherit this run's cancellation.
            let tools = LiveTools::spawn(Arc::clone(&session), Box::new(approve_cb));
            if let Err(message) =
                gemini::run(&endpoint, Arc::clone(&session), tools, audio_rx).await
            {
                session.emit(LiveEvent::Error { message });
            }
        },
        move || {
            gemini::save_turn(&context, crate::MemoryStore::open_default().ok().as_ref());
            context.emit(LiveEvent::Closed);
        },
    )
}

fn spawn_cancellable_live_session<F>(
    chat_id: String,
    audio_tx: mpsc::UnboundedSender<Vec<u8>>,
    session: F,
    on_closed: impl FnOnce() + Send + 'static,
) -> LiveSessionHandle
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let cancellation = CancellationToken::new();
    let session_cancellation = cancellation.clone();
    tokio::spawn(async move {
        crate::orchestration::run_control::scope_with_token(
            &chat_id,
            session_cancellation.clone(),
            async move {
                tokio::select! {
                    biased;
                    _ = session_cancellation.cancelled() => {},
                    _ = session => {},
                }
            },
        )
        .await;
        on_closed();
    });
    LiveSessionHandle {
        audio_tx,
        cancellation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ApprovalRegistry;
    use std::time::Duration;
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn stopping_voice_releases_pending_approval_and_emits_closed() {
        let registry = Arc::new(ApprovalRegistry::default());
        let pending = registry.clone();
        let (token_tx, token_rx) = oneshot::channel();
        let (closed_tx, mut closed_rx) = oneshot::channel();
        let (audio_tx, _audio_rx) = mpsc::unbounded_channel();
        let handle = spawn_cancellable_live_session(
            uuid::Uuid::new_v4().to_string(),
            audio_tx,
            async move {
                pending
                    .request(|token| {
                        token_tx.send(token.to_owned()).unwrap();
                        Ok(())
                    })
                    .await
                    .unwrap();
            },
            move || {
                let _ = closed_tx.send(());
            },
        );
        let token = token_rx.await.unwrap();
        drop(handle);
        let result = tokio::time::timeout(Duration::from_secs(5), &mut closed_rx).await;
        if result.is_err() {
            registry.resolve(&token, false, None);
            let _ = closed_rx.await;
        }
        assert!(
            matches!(result, Ok(Ok(()))),
            "voice stop did not release approval wait: {result:?}"
        );
        assert!(!registry.resolve(&token, true, None));
    }

    #[tokio::test]
    async fn stopping_voice_closes_a_session_waiting_on_transport() {
        let (ready_tx, ready_rx) = oneshot::channel();
        let (io_tx, io_rx) = oneshot::channel();
        let (closed_tx, mut closed_rx) = oneshot::channel();
        let (audio_tx, _audio_rx) = mpsc::unbounded_channel();
        let handle = spawn_cancellable_live_session(
            uuid::Uuid::new_v4().to_string(),
            audio_tx,
            async move {
                ready_tx.send(()).unwrap();
                let _ = io_rx.await;
            },
            move || {
                let _ = closed_tx.send(());
            },
        );
        ready_rx.await.unwrap();
        drop(handle);
        let result = tokio::time::timeout(Duration::from_secs(5), &mut closed_rx).await;
        if result.is_err() {
            let _ = io_tx.send(());
            let _ = closed_rx.await;
        }
        assert!(
            matches!(result, Ok(Ok(()))),
            "voice stop waited for transport: {result:?}"
        );
    }

    #[test]
    fn approval_requested_event_serializes_with_camel_case_type() {
        let ev = LiveEvent::ApprovalRequested {
            token: "tok-123".to_string(),
            approval: AgentApproval::RunShell {
                command: "cargo test".to_string(),
                mode: "workspace-write".to_string(),
                background: false,
            },
        };
        let v = serde_json::to_value(&ev).expect("serialize ApprovalRequested");
        assert_eq!(v["type"], "approvalRequested");
        assert_eq!(v["token"], "tok-123");
        assert_eq!(v["approval"]["RunShell"]["command"], "cargo test");
    }

    #[test]
    fn a_missing_mode_is_gemini_and_the_reserved_mode_cannot_start() {
        assert_eq!(LiveMode::parse(None), Ok(LiveMode::GeminiLive));
        assert_eq!(LiveMode::parse(Some(" ")), Ok(LiveMode::GeminiLive));
        assert_eq!(
            LiveMode::parse(Some("computerControl")),
            Ok(LiveMode::ComputerControl)
        );
        assert!(LiveMode::parse(Some("other")).is_err());
        assert!(!LiveMode::ComputerControl.is_available());
    }
}
