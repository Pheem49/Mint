//! Gemini Live: realtime voice over Google's Live API (`BidiGenerateContent` WebSocket).
//!
//! One Live session outlives its connections. Google closes each connection after a while
//! (announced with `goAway`) and networks drop, so [`run`] reconnects and resumes the
//! conversation from the latest resumption handle. Without a usable handle it starts a new
//! server-side conversation, whose prompt carries the recent turns from memory.
//!
//! The API's message shapes and model ids change; check Google's Live API reference if the
//! server rejects the setup message.

mod setup;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use futures_util::{Sink, SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

use super::tools::{FinishedTool, LiveImage, LiveTools, ToolCall};
use super::{LiveContext, LiveEvent};

pub(super) const LIVE_WS_URL: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const PROVIDER: &str = "gemini";

/// Limit for connecting, and again for the server to accept the setup.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A connection that lasted this long was working, so its loss is not a repeated failure.
const HEALTHY_AFTER: Duration = Duration::from_secs(30);
const MAX_FAILED_RECONNECTS: u32 = 5;
const PING_INTERVAL: Duration = Duration::from_secs(10);
const SILENT_CONNECTION_LIMIT: Duration = Duration::from_secs(35);
/// Speech kept while there is no connection: 2 seconds of 16kHz PCM16.
const MAX_BUFFERED_AUDIO_BYTES: usize = 64_000;

/// Saves the turn in progress, if any.
pub(super) fn save_turn(context: &LiveContext, memory: Option<&crate::MemoryStore>) {
    if let Some(memory) = memory
        && let Ok(mut turn) = context.turn.lock()
    {
        let _ = turn.flush_to_memory(
            memory,
            &context.chat_id,
            &context.workspace_root,
            PROVIDER,
            &setup::resolve_live_model(&context.config),
        );
    }
}

/// Holds the conversation until the caller stops it or it cannot be continued.
pub(super) async fn run(
    endpoint: &str,
    context: Arc<LiveContext>,
    tools: LiveTools,
    mut audio_rx: mpsc::UnboundedReceiver<Vec<u8>>,
) -> Result<(), String> {
    let api_key = setup::resolve_api_key(&context.config);
    if api_key.trim().is_empty() {
        return Err("Gemini API key is not configured".into());
    }
    let mut session = Session {
        url: format!("{endpoint}?key={}", api_key.trim()),
        memory: crate::MemoryStore::open_default().ok(),
        context,
        tools,
        setup: Value::Null,
        resume_handle: None,
        connection: 0,
        ready_at: None,
        replies: VecDeque::new(),
    };
    let mut was_ready = false;
    let mut failures = 0;
    loop {
        let end = session.run_connection(&mut audio_rx).await;
        let lived = session.ready_at.take().map(|ready_at| ready_at.elapsed());
        was_ready |= lived.is_some();
        let reason = match end {
            ConnectionEnd::Stopped => return Ok(()),
            ConnectionEnd::Renew => "Gemini Live keeps ending the connection".to_string(),
            // Never accepted: a bad key, model or setup, which retrying cannot fix.
            ConnectionEnd::Lost(message) if !was_ready => return Err(message),
            ConnectionEnd::Lost(message) => {
                eprintln!("[live] connection lost: {message}");
                message
            }
        };
        failures = if lived.is_some_and(|lived| lived >= HEALTHY_AFTER) {
            0
        } else {
            failures + 1
        };
        if failures > MAX_FAILED_RECONNECTS {
            return Err(reason);
        }
        if lived.is_none() && failures >= 2 {
            // The handle may have expired or been refused.
            session.resume_handle = None;
        }
        session.context.emit(LiveEvent::Reconnecting);
        if failures > 0 {
            tokio::time::sleep(Duration::from_millis(500 << (failures - 1))).await;
        }
    }
}

enum ConnectionEnd {
    /// The caller stopped sending audio for good.
    Stopped,
    /// The server is about to close and nothing is in flight: reconnect now.
    Renew,
    Lost(String),
}

/// A tool result the model has not received yet.
struct ToolReply {
    call: ToolCall,
    response: Value,
    image: Option<LiveImage>,
}

struct Session {
    url: String,
    memory: Option<crate::MemoryStore>,
    context: Arc<LiveContext>,
    tools: LiveTools,
    /// Kept so a resumed conversation is described exactly as when it began.
    setup: Value,
    resume_handle: Option<String>,
    /// Counts connections; see [`ToolCall::connection`].
    connection: u64,
    ready_at: Option<Instant>,
    replies: VecDeque<ToolReply>,
}

/// What the server has said on the current connection.
#[derive(Default)]
struct ConnectionState {
    going_away: bool,
    /// Someone is mid-turn, so reconnecting now would lose words.
    in_turn: bool,
    resumable: bool,
    pace: Pace,
}

/// Logs how long each reply took, to tell a slow model from a slow connection.
#[derive(Default)]
struct Pace {
    last_speech: Option<Instant>,
    /// The room's background level: drops at once, rises slowly, so steady noise is not speech.
    background: f32,
    replying: bool,
}

impl Pace {
    fn heard(&mut self, pcm: &[u8]) {
        let level = loudness(pcm);
        self.background = if self.background == 0.0 {
            level
        } else {
            level.min(self.background * 1.005)
        }
        .max(1.0);
        if level > 200.0 && level > self.background * 3.0 {
            self.last_speech = Some(Instant::now());
        }
    }

    fn received(&mut self, event: &LiveEvent) {
        match event {
            LiveEvent::AudioChunk { .. } if !self.replying => {
                self.replying = true;
                if let Some(speech) = self.last_speech.take() {
                    eprintln!(
                        "[live] reply began {}ms after the user stopped talking",
                        speech.elapsed().as_millis()
                    );
                }
            }
            LiveEvent::Interrupted => {
                self.replying = false;
                eprintln!("[live] reply interrupted");
            }
            LiveEvent::TurnComplete => self.replying = false,
            _ => {}
        }
    }
}

/// Mean absolute sample of PCM16 audio.
fn loudness(pcm: &[u8]) -> f32 {
    let samples = pcm.chunks_exact(2);
    let count = samples.len().max(1) as f32;
    let total: u64 = samples
        .map(|sample| u64::from(i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs()))
        .sum();
    total as f32 / count
}

impl Session {
    async fn run_connection(
        &mut self,
        audio_rx: &mut mpsc::UnboundedReceiver<Vec<u8>>,
    ) -> ConnectionEnd {
        self.connection += 1;
        let started = Instant::now();
        let connecting = tokio_tungstenite::connect_async(self.url.as_str());
        let stream = match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
            Ok(Ok((stream, _))) => stream,
            Ok(Err(error)) => {
                return ConnectionEnd::Lost(format!("unable to connect to Gemini Live: {error}"));
            }
            Err(_) => return ConnectionEnd::Lost("timed out connecting to Gemini Live".into()),
        };
        let (mut write, mut read) = stream.split();

        let setup = match &self.resume_handle {
            Some(handle) => setup::resume_setup(&self.setup, handle),
            None => {
                // The new conversation learns the latest turns from memory.
                save_turn(&self.context, self.memory.as_ref());
                self.setup = setup::setup_message(
                    &self.context.config,
                    &self.context.workspace_root,
                    &self.context.chat_id,
                    self.memory.as_ref(),
                );
                self.setup.clone()
            }
        };
        if let Err(message) = send(&mut write, setup).await {
            return ConnectionEnd::Lost(message);
        }

        let setup_deadline = tokio::time::sleep(CONNECT_TIMEOUT);
        tokio::pin!(setup_deadline);
        let mut ping = tokio::time::interval(PING_INTERVAL);
        let mut last_heard = Instant::now();
        let mut answers_pings = false;
        let mut state = ConnectionState::default();

        loop {
            let ready = self.ready_at.is_some();
            tokio::select! {
                _ = &mut setup_deadline, if !ready => {
                    return ConnectionEnd::Lost("Gemini Live did not accept the session in time".into());
                }
                _ = ping.tick() => {
                    // A network that vanished leaves the socket open but silent.
                    if answers_pings && last_heard.elapsed() > SILENT_CONNECTION_LIMIT {
                        return ConnectionEnd::Lost("Gemini Live stopped responding".into());
                    }
                    if write.send(Message::Ping(Vec::new().into())).await.is_err() {
                        return ConnectionEnd::Lost("Gemini Live connection was lost".into());
                    }
                }
                Some(finished) = self.tools.next_finished() => {
                    self.queue_reply(finished);
                    if ready && let Err(message) = self.send_replies(&mut write).await {
                        return ConnectionEnd::Lost(message);
                    }
                }
                chunk = audio_rx.recv(), if ready => {
                    let Some(pcm) = chunk else {
                        let _ = write.close().await;
                        return ConnectionEnd::Stopped;
                    };
                    state.pace.heard(&pcm);
                    if let Err(message) = send(&mut write, audio_message(&pcm)).await {
                        return ConnectionEnd::Lost(message);
                    }
                }
                message = read.next() => {
                    last_heard = Instant::now();
                    let value = match message {
                        // JSON arrives in binary frames as well as text ones.
                        Some(Ok(Message::Text(text))) => serde_json::from_str::<Value>(&text),
                        Some(Ok(Message::Binary(bytes))) => serde_json::from_slice(&bytes),
                        Some(Ok(Message::Pong(_))) => {
                            answers_pings = true;
                            continue;
                        }
                        Some(Ok(Message::Close(frame))) => {
                            let reason = frame
                                .map(|frame| format!("{} ({})", frame.code, frame.reason))
                                .unwrap_or_else(|| "no reason given".into());
                            return ConnectionEnd::Lost(format!(
                                "Gemini Live closed the connection: {reason}"
                            ));
                        }
                        Some(Ok(_)) => continue,
                        Some(Err(error)) => {
                            return ConnectionEnd::Lost(format!("Gemini Live websocket error: {error}"));
                        }
                        None => return ConnectionEnd::Lost("Gemini Live connection was closed".into()),
                    };
                    let Ok(value) = value else { continue };
                    if let Err(message) = self.receive(&value, &mut state) {
                        return ConnectionEnd::Lost(message);
                    }
                    if !ready && self.ready_at.is_some() {
                        eprintln!("[live] ready after {}ms", started.elapsed().as_millis());
                        if let Err(message) = self.send_replies(&mut write).await {
                            return ConnectionEnd::Lost(message);
                        }
                        for pcm in take_recent_audio(audio_rx, MAX_BUFFERED_AUDIO_BYTES) {
                            if let Err(message) = send(&mut write, audio_message(&pcm)).await {
                                return ConnectionEnd::Lost(message);
                            }
                        }
                    }
                }
            }
            if state.going_away && state.resumable && !state.in_turn && self.tools.is_idle() {
                let _ = write.close().await;
                return ConnectionEnd::Renew;
            }
        }
    }

    /// Handles one server message. An error means the server refused to continue.
    fn receive(&mut self, value: &Value, state: &mut ConnectionState) -> Result<(), String> {
        if let Some(error) = value.get("error") {
            return Err(error["message"]
                .as_str()
                .unwrap_or("Gemini Live reported an error")
                .to_string());
        }
        if value.get("setupComplete").is_some() {
            self.ready_at = Some(Instant::now());
            self.context.emit(LiveEvent::Ready);
        }
        if let Some(update) = value.get("sessionResumptionUpdate") {
            let handle = update["newHandle"].as_str().unwrap_or_default();
            state.resumable = update["resumable"].as_bool() == Some(true) && !handle.is_empty();
            if state.resumable {
                self.resume_handle = Some(handle.to_string());
            }
        }

        if let Some(usage) = value.get("usageMetadata") {
            eprintln!(
                "[live] tokens: prompt {}, thinking {}, reply {}",
                usage["promptTokenCount"], usage["thoughtsTokenCount"], usage["responseTokenCount"]
            );
        }
        for event in server_content_events(value) {
            state.pace.received(&event);
            match &event {
                LiveEvent::Transcript { role, text } => {
                    state.in_turn = true;
                    if role == "user" {
                        let starts_new_turn = self
                            .context
                            .turn
                            .lock()
                            .is_ok_and(|turn| turn.should_flush_before_user_transcript());
                        if starts_new_turn {
                            save_turn(&self.context, self.memory.as_ref());
                        }
                    }
                    if let Ok(mut turn) = self.context.turn.lock() {
                        if role == "user" {
                            turn.push_user_transcript(text);
                        } else {
                            turn.push_assistant_transcript(text);
                        }
                    }
                }
                LiveEvent::AudioChunk { .. } => state.in_turn = true,
                LiveEvent::TurnComplete | LiveEvent::Interrupted => {
                    state.in_turn = false;
                    save_turn(&self.context, self.memory.as_ref());
                }
                _ => {}
            }
            self.context.emit(event);
        }

        for call in value["toolCall"]["functionCalls"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let (action, input) = setup::resolve_live_tool_call(call);
            self.tools.start(ToolCall {
                id: call["id"].as_str().unwrap_or_default().to_string(),
                name: call["name"].as_str().unwrap_or_default().to_string(),
                action,
                input,
                connection: self.connection,
            });
        }
        for id in value["toolCallCancellation"]["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            self.tools.cancel(id);
        }
        state.going_away |= value.get("goAway").is_some();
        Ok(())
    }

    fn queue_reply(&mut self, finished: FinishedTool) {
        let (response, image) = match finished.outcome {
            Some(Ok(result)) => (json!({ "result": result.text }), result.image),
            Some(Err(error)) => (json!({ "error": error }), None),
            // The model withdrew the call and expects no answer.
            None => return,
        };
        self.replies.push_back(ToolReply {
            call: finished.call,
            response,
            image,
        });
    }

    async fn send_replies<W>(&mut self, write: &mut W) -> Result<(), String>
    where
        W: Sink<Message> + Unpin,
        W::Error: std::fmt::Display,
    {
        while let Some(reply) = self.replies.front() {
            // The answer makes the model speak, so what it must see goes first.
            if let Some(image) = &reply.image {
                send(write, image_message(image)).await?;
            }
            send(write, reply_message(reply, self.connection)).await?;
            self.replies.pop_front();
        }
        Ok(())
    }
}

/// Answers a tool call. A call from an earlier connection has no id here, so its result is
/// told to the model as text.
fn reply_message(reply: &ToolReply, connection: u64) -> Value {
    if reply.call.connection == connection {
        return json!({
            "toolResponse": {
                "functionResponses": [{
                    "id": reply.call.id,
                    "name": reply.call.name,
                    "response": reply.response
                }]
            }
        });
    }
    json!({
        "realtimeInput": {
            "text": format!(
                "[Mint system note, not spoken by the user] The connection was renewed while your `{}` tool call was running. It has finished, so do not call it again. Tell the user the outcome. Result: {}",
                reply.call.action, reply.response
            )
        }
    })
}

/// A function response has no documented place for an image, so it travels as a video frame.
fn image_message(image: &LiveImage) -> Value {
    json!({
        "realtimeInput": {
            "video": { "data": image.data, "mimeType": image.mime_type }
        }
    })
}

fn audio_message(pcm: &[u8]) -> Value {
    json!({
        "realtimeInput": {
            "audio": {
                "data": BASE64_STANDARD.encode(pcm),
                "mimeType": "audio/pcm;rate=16000"
            }
        }
    })
}

async fn send<W>(write: &mut W, message: Value) -> Result<(), String>
where
    W: Sink<Message> + Unpin,
    W::Error: std::fmt::Display,
{
    write
        .send(Message::Text(message.to_string().into()))
        .await
        .map_err(|error| format!("failed to send to Gemini Live: {error}"))
}

/// Empties the microphone queue, keeping only its newest `max_bytes`.
fn take_recent_audio(
    audio_rx: &mut mpsc::UnboundedReceiver<Vec<u8>>,
    max_bytes: usize,
) -> VecDeque<Vec<u8>> {
    let mut recent = VecDeque::new();
    let mut bytes = 0;
    while let Ok(pcm) = audio_rx.try_recv() {
        bytes += pcm.len();
        recent.push_back(pcm);
        while bytes > max_bytes
            && let Some(oldest) = recent.pop_front()
        {
            bytes -= oldest.len();
        }
    }
    recent
}

fn server_content_events(value: &Value) -> Vec<LiveEvent> {
    let content = &value["serverContent"];
    let mut events = Vec::new();
    for part in content["modelTurn"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(data) = part["inlineData"]["data"].as_str() {
            events.push(LiveEvent::AudioChunk { data: data.into() });
        }
    }
    for (field, role) in [
        ("outputTranscription", "assistant"),
        ("inputTranscription", "user"),
    ] {
        if let Some(text) = content[field]["text"].as_str()
            && !text.is_empty()
        {
            events.push(LiveEvent::Transcript {
                role: role.into(),
                text: text.into(),
            });
        }
    }
    if content["interrupted"].as_bool() == Some(true) {
        events.push(LiveEvent::Interrupted);
    }
    if content["turnComplete"].as_bool() == Some(true) {
        events.push(LiveEvent::TurnComplete);
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interruption_and_turn_completion_are_distinct_events() {
        assert!(matches!(
            server_content_events(&json!({ "serverContent": { "interrupted": true } }))[..],
            [LiveEvent::Interrupted]
        ));
        assert!(matches!(
            server_content_events(&json!({ "serverContent": { "turnComplete": true } }))[..],
            [LiveEvent::TurnComplete]
        ));
    }

    #[test]
    fn steady_room_noise_is_not_speech() {
        let chunk = |level: i16| level.to_le_bytes().repeat(100);
        let mut pace = Pace::default();
        for _ in 0..50 {
            pace.heard(&chunk(-900));
        }
        assert!(pace.last_speech.is_none());
        pace.heard(&chunk(-6000));
        assert!(pace.last_speech.is_some());
    }

    #[test]
    fn audio_spoken_while_disconnected_keeps_only_the_newest_part() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        for chunk in 0..5u8 {
            tx.send(vec![chunk; 10]).unwrap();
        }
        let kept = take_recent_audio(&mut rx, 25);
        assert_eq!(kept, [vec![3; 10], vec![4; 10]]);
    }
}
