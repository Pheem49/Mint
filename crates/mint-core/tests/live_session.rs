//! Gemini Live sessions against a local server playing Google's side.

use std::sync::{Arc, Once};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use futures_util::{SinkExt, StreamExt};
use mint_core::{ApprovalRegistry, LiveEvent, LiveMode, LiveSessionHandle, MintConfig};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};

const WAIT: Duration = Duration::from_secs(20);

struct Google {
    listener: TcpListener,
}

struct Connection {
    socket: WebSocketStream<TcpStream>,
    setup: Value,
}

impl Google {
    async fn accept(&self) -> Connection {
        let (stream, _) = tokio::time::timeout(WAIT, self.listener.accept())
            .await
            .expect("Mint did not connect")
            .unwrap();
        let mut connection = Connection {
            socket: tokio_tungstenite::accept_async(stream).await.unwrap(),
            setup: Value::Null,
        };
        connection.setup = connection.receive().await["setup"].take();
        connection
    }

    async fn accept_ready(&self) -> Connection {
        let mut connection = self.accept().await;
        connection.send(json!({ "setupComplete": {} })).await;
        connection
    }
}

impl Connection {
    async fn send(&mut self, value: Value) {
        // Google sends its JSON in binary frames.
        let bytes = value.to_string().into_bytes();
        self.socket
            .send(Message::Binary(bytes.into()))
            .await
            .unwrap();
    }

    async fn receive(&mut self) -> Value {
        // One limit for the whole wait: Mint's pings must not extend it.
        tokio::time::timeout(WAIT, async {
            loop {
                let message = self
                    .socket
                    .next()
                    .await
                    .expect("Mint closed the connection")
                    .unwrap();
                if let Message::Text(text) = message {
                    return serde_json::from_str(&text).unwrap();
                }
            }
        })
        .await
        .expect("Mint sent nothing")
    }

    async fn call(&mut self, id: &str, name: &str, args: Value) {
        self.send(json!({ "toolCall": { "functionCalls": [{
            "id": id, "name": name, "args": args
        }] } }))
        .await;
    }

    async fn call_shell(&mut self, id: &str) {
        self.call(id, "run_shell", json!({ "command": "touch live-tool-ran" }))
            .await;
    }
}

struct Call {
    google: Google,
    handle: LiveSessionHandle,
    events: UnboundedReceiver<LiveEvent>,
    approvals: Arc<ApprovalRegistry>,
    _workspace: Workspace,
}

struct Workspace(std::path::PathBuf);
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Call {
    async fn start() -> Self {
        Self::start_with(json!({})).await
    }

    async fn start_with(mcp_servers: Value) -> Self {
        // Keep the user's real configuration and memory out of the test.
        static ISOLATE: Once = Once::new();
        ISOLATE.call_once(|| {
            let dir = std::env::temp_dir().join(format!("mint-live-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            unsafe { std::env::set_var("MINT_CONFIG_DIR", dir) };
        });
        let workspace = std::env::temp_dir().join(format!("mint-live-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&workspace).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("ws://{}/live", listener.local_addr().unwrap());
        let approvals = Arc::new(ApprovalRegistry::default());
        let mut config = MintConfig {
            api_key: "test-key".into(),
            ..MintConfig::default()
        };
        config.extra.insert("mcpServers".into(), mcp_servers);
        let (tx, events) = unbounded_channel();
        let (registry, approval_tx) = (approvals.clone(), tx.clone());
        let handle = mint_core::live::start_gemini(
            &endpoint,
            config,
            workspace.clone(),
            uuid::Uuid::new_v4().to_string(),
            move |approval| {
                registry.request_blocking(|token| {
                    approval_tx
                        .send(LiveEvent::ApprovalRequested {
                            token: token.into(),
                            approval: approval.clone(),
                        })
                        .map_err(|error| error.to_string())
                })
            },
            move |event| {
                let _ = tx.send(event);
            },
        );
        Self {
            google: Google { listener },
            handle,
            events,
            approvals,
            _workspace: Workspace(workspace),
        }
    }

    /// Events up to and including the first of this type.
    async fn until(&mut self, kind: &str) -> Vec<Value> {
        let mut seen = Vec::new();
        loop {
            let event = tokio::time::timeout(WAIT, self.events.recv())
                .await
                .unwrap_or_else(|_| panic!("no {kind} event; saw {seen:?}"))
                .unwrap_or_else(|| panic!("events ended without {kind}; saw {seen:?}"));
            seen.push(serde_json::to_value(event).unwrap());
            if seen.last().unwrap()["type"] == kind {
                return seen;
            }
        }
    }

    async fn last(&mut self, kind: &str) -> Value {
        self.until(kind).await.pop().unwrap()
    }
}

fn audio(message: &Value) -> Vec<u8> {
    BASE64
        .decode(message["realtimeInput"]["audio"]["data"].as_str().unwrap())
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_resumes_when_google_renews_the_connection() {
    let mut call = Call::start().await;
    let mut first = call.google.accept_ready().await;
    assert_eq!(first.setup["sessionResumption"], json!({}));
    assert!(
        !first.setup["tools"].to_string().contains("mcp_tool"),
        "no MCP server is connected"
    );
    assert_eq!(
        first.setup["contextWindowCompression"],
        json!({ "slidingWindow": {} })
    );
    call.until("ready").await;

    first
        .send(json!({ "sessionResumptionUpdate": { "newHandle": "h1", "resumable": true } }))
        .await;
    first
        .send(json!({ "serverContent": { "outputTranscription": { "text": "hello" } } }))
        .await;
    first.send(json!({ "goAway": { "timeLeft": "50s" } })).await;
    call.until("transcript").await;
    // The reply is unfinished, so the connection is still in use.
    call.handle.push_audio(vec![1, 2]).unwrap();
    assert_eq!(audio(&first.receive().await), [1, 2]);

    first
        .send(json!({ "serverContent": { "turnComplete": true } }))
        .await;
    let mut second = call.google.accept_ready().await;
    assert_eq!(second.setup["sessionResumption"], json!({ "handle": "h1" }));
    assert_eq!(second.setup["tools"], first.setup["tools"]);
    let events = call.until("ready").await;
    assert!(events.iter().any(|event| event["type"] == "reconnecting"));
    assert!(events.iter().all(|event| event["type"] != "closed"));

    call.handle.push_audio(vec![3, 4]).unwrap();
    assert_eq!(audio(&second.receive().await), [3, 4]);

    drop(call.handle);
    while let Some(event) = call.events.recv().await {
        if matches!(event, LiveEvent::Closed) {
            return;
        }
    }
    panic!("ending the call did not close it");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_conversation_continues_while_a_tool_waits_for_approval() {
    let mut call = Call::start().await;
    let mut google = call.google.accept_ready().await;
    google.call_shell("call-1").await;
    let events = call.until("approvalRequested").await;
    assert!(events.iter().any(|event| event["type"] == "toolStarted"));

    call.handle.push_audio(vec![7, 7]).unwrap();
    assert_eq!(audio(&google.receive().await), [7, 7]);
    google
        .send(json!({ "serverContent": { "outputTranscription": { "text": "waiting" } } }))
        .await;
    call.until("transcript").await;

    let token = events.last().unwrap()["token"].as_str().unwrap();
    assert!(call.approvals.resolve(token, false, None));
    let status = call.last("toolStatus").await;
    assert_eq!(status["cancelled"], false);
    let reply = google.receive().await;
    let response = &reply["toolResponse"]["functionResponses"][0];
    assert_eq!(response["id"], "call-1");
    assert_eq!(response["name"], "run_shell");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_withdrawn_tool_call_is_cancelled_and_not_answered() {
    let mut call = Call::start().await;
    let mut google = call.google.accept_ready().await;
    google.call_shell("call-1").await;
    let token = call.last("approvalRequested").await["token"].clone();
    google
        .send(json!({ "toolCallCancellation": { "ids": ["call-1"] } }))
        .await;
    assert_eq!(call.last("toolStatus").await["cancelled"], true);
    assert!(
        !call.approvals.resolve(token.as_str().unwrap(), true, None),
        "a cancelled tool must not be approvable"
    );

    call.handle.push_audio(vec![9, 9]).unwrap();
    assert_eq!(audio(&google.receive().await), [9, 9]);
    assert!(!call._workspace.0.join("live-tool-ran").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_result_survives_a_dropped_connection() {
    let mut call = Call::start().await;
    let mut google = call.google.accept_ready().await;
    google
        .send(json!({ "sessionResumptionUpdate": { "newHandle": "h1", "resumable": true } }))
        .await;
    google.call_shell("call-1").await;
    let token = call.last("approvalRequested").await["token"].clone();
    drop(google);

    let mut google = call.google.accept_ready().await;
    assert_eq!(google.setup["sessionResumption"], json!({ "handle": "h1" }));
    call.until("ready").await;
    assert!(call.approvals.resolve(token.as_str().unwrap(), false, None));
    let reply = google.receive().await;
    let text = reply["realtimeInput"]["text"].as_str().unwrap();
    assert!(text.contains("run_shell"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_session_reports_why_without_retrying() {
    let mut call = Call::start().await;
    let mut google = call.google.accept().await;
    google
        .send(json!({ "error": { "message": "model not found" } }))
        .await;
    let events = call.until("closed").await;
    assert_eq!(events[0]["message"], "model not found");
    assert!(events.iter().all(|event| event["type"] != "reconnecting"));
}

/// Offers `look`, which returns the picture it was started with.
#[cfg(unix)]
const MCP_SERVER: &str = r#"
import json, sys
schema = {"type": "object", "required": ["screen"], "properties": {"screen": {"type": "integer"}}}
tools = [{"name": "look", "description": "Take a picture.", "inputSchema": schema, "outputSchema": {"type": "object", "title": "x" * 9000}}]
for line in sys.stdin:
    r = json.loads(line)
    m = r.get("method")
    if m == "initialize": result = {}
    elif m == "tools/list": result = {"tools": tools}
    elif m == "tools/call": result = {"content": [{"type": "text", "text": "done"}, {"type": "image", "mimeType": "image/png", "data": sys.argv[1]}]}
    else: continue
    print(json.dumps({"jsonrpc": "2.0", "id": r["id"], "result": result}), flush=True)
"#;

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_live_model_finds_uses_and_sees_an_mcp_tool() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(1920, 1080)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let server = format!("camera-{}", uuid::Uuid::new_v4());
    let mut call = Call::start_with(json!({
        (server.as_str()): {
            "command": "python3",
            "args": ["-u", "-c", MCP_SERVER, BASE64.encode(png.into_inner())],
            "timeoutSecs": 10
        },
        "switched-off": { "command": "python3", "disabled": true }
    }))
    .await;
    let mut google = call.google.accept_ready().await;

    let prompt = google.setup["systemInstruction"].to_string();
    assert!(prompt.contains(&server) && !prompt.contains("switched-off"));
    let declarations = google.setup["tools"][0]["functionDeclarations"]
        .as_array()
        .unwrap();
    for name in ["mcp_tool", "mcp_list_tools"] {
        let tool = declarations.iter().find(|tool| tool["name"] == name);
        assert_eq!(
            tool.unwrap()["parameters"]["properties"]["server"]["enum"],
            json!([server])
        );
    }

    google
        .call("1", "mcp_list_tools", json!({ "server": server }))
        .await;
    let token = call.last("approvalRequested").await["token"].clone();
    assert!(call.approvals.resolve(token.as_str().unwrap(), true, None));
    let reply = google.receive().await.to_string();
    assert!(reply.contains("look(screen): Take a picture."), "{reply}");
    assert!(reply.len() < 1_000, "{reply}");
    call.last("toolStatus").await;

    // Reading more about the same server is not asked again.
    google
        .call(
            "2",
            "mcp_list_tools",
            json!({ "server": server, "tool": "look" }),
        )
        .await;
    let events = call.until("toolStatus").await;
    assert!(events.iter().all(|e| e["type"] != "approvalRequested"));
    let reply = google.receive().await.to_string();
    assert!(reply.contains("screen: integer"), "{reply}");

    // Using it still is.
    google
        .call(
            "3",
            "mcp_tool",
            json!({ "server": server, "tool": "look", "arguments": { "screen": 1 } }),
        )
        .await;
    let token = call.last("approvalRequested").await["token"].clone();
    assert!(call.approvals.resolve(token.as_str().unwrap(), true, None));
    let frame = google.receive().await;
    let frame = &frame["realtimeInput"]["video"];
    assert_eq!(frame["mimeType"], "image/jpeg");
    let jpeg = BASE64.decode(frame["data"].as_str().unwrap()).unwrap();
    assert_eq!(image::load_from_memory(&jpeg).unwrap().width(), 1280);
    let reply = google.receive().await;
    let response = &reply["toolResponse"]["functionResponses"][0];
    assert_eq!(response["id"], "3");
    let text = response["response"]["result"].as_str().unwrap();
    assert!(
        text.contains("done") && text.contains("1920 x 1080"),
        "{text}"
    );
    mint_core::mcp::close_mcp_session(&server);
}

#[tokio::test]
async fn the_reserved_mode_does_not_start() {
    let started = mint_core::start_live_session(
        LiveMode::ComputerControl,
        MintConfig::default(),
        std::env::temp_dir(),
        String::new(),
        |_| Err("no approvals".into()),
        |_| {},
    );
    assert!(started.is_err_and(|error| error.contains("not available")));
}
