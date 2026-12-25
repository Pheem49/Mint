//! Real end-to-end HTTP + NDJSON live tests for:
//! 1. Interactive/background SubagentManager (`/api/subagents/live*`, `/api/subagents/stream`)
//! 2. Co-op multi-agent workspace (`/api/coop/*`)

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use mint_core::orchestration::AgentProgress;
use mint_core::swarm::{AgentPermissions, SUBAGENT_MANAGER, tag_subagent_progress};
use serde_json::{Value, json};

fn free_addr() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    addr
}

fn http_json(addr: SocketAddr, method: &str, path: &str, body: Option<Value>) -> (String, Value) {
    let payload = body.map(|v| v.to_string()).unwrap_or_default();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    if payload.is_empty() {
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
    } else {
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
            payload.len()
        )
        .unwrap();
    }
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let (head, resp_body) = raw.split_once("\r\n\r\n").expect("valid HTTP response");
    let status = head.lines().next().unwrap_or("").to_string();
    let parsed: Value =
        serde_json::from_str(resp_body).unwrap_or_else(|_| json!({ "raw": resp_body }));
    (status, parsed)
}

fn percent_encode_segment(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_subagent_http_stream_steering_and_individual_stop() {
    let addr = free_addr();
    let server = tokio::spawn(async move {
        let _ = mint_core::api_server::start_api_server_on(addr).await;
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    while TcpStream::connect(addr).is_err() {
        assert!(Instant::now() < deadline, "api_server did not bind in time");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let chat_id = format!("e2e-subagent-{}", uuid::Uuid::new_v4().simple());
    let tracer_id = format!("{chat_id}::subagent::tracer::1111");
    let reviewer_id = format!("{chat_id}::subagent::reviewer::2222");

    // 1. Open live NDJSON stream `/api/subagents/stream?chatId=...`
    let mut stream_conn = TcpStream::connect(addr).unwrap();
    stream_conn
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    write!(
        stream_conn,
        "GET /api/subagents/stream?chatId={chat_id} HTTP/1.1\r\nHost: localhost\r\n\r\n"
    )
    .unwrap();
    let mut reader = BufReader::new(stream_conn);
    let mut header_line = String::new();
    reader.read_line(&mut header_line).unwrap();
    assert!(
        header_line.contains("200 OK"),
        "stream status: {header_line}"
    );
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).unwrap();
        if h.trim().is_empty() {
            break;
        }
    }

    // 2. Start 2 subagents concurrently
    SUBAGENT_MANAGER.register_sync_session(
        tracer_id.clone(),
        chat_id.clone(),
        "tracer".into(),
        "research".into(),
        "Trace API routes".into(),
        "sys".into(),
        PathBuf::from("."),
        AgentPermissions::unrestricted(),
        None,
        None,
        None,
    );
    SUBAGENT_MANAGER.register_sync_session(
        reviewer_id.clone(),
        chat_id.clone(),
        "reviewer".into(),
        "explorer".into(),
        "Audit standards".into(),
        "sys".into(),
        PathBuf::from("."),
        AgentPermissions::unrestricted(),
        None,
        None,
        None,
    );

    // 3. Emit live ThinkingDelta (28s) + ToolStart on `tracer`
    SUBAGENT_MANAGER.record_progress(
        &tracer_id,
        tag_subagent_progress(
            AgentProgress::ThinkingDelta {
                id: "think-e2e".into(),
                delta: "Verifying concurrent write semaphores.".into(),
                elapsed_ms: 28_000,
                subagent: None,
            },
            "tracer",
        ),
    );
    SUBAGENT_MANAGER.record_progress(
        &tracer_id,
        tag_subagent_progress(
            AgentProgress::ToolStart {
                call_id: Some("call-e2e-1".into()),
                action: "read_file".into(),
                input: json!({ "path": "crates/mint-core/src/api_server.rs", "startLine": 450, "endLine": 480 }),
                subagent: None,
            },
            "tracer",
        ),
    );

    // Read 4 live NDJSON events from the stream (2 Started + 1 ThinkingDelta + 1 ToolStart)
    let mut streamed_events = Vec::new();
    while streamed_events.len() < 4 {
        let mut line = String::new();
        assert_ne!(
            reader.read_line(&mut line).unwrap(),
            0,
            "stream closed early"
        );
        // Blank lines are keepalives, and the first one is sent right away.
        if line.trim().is_empty() {
            continue;
        }
        let ev: Value = serde_json::from_str(line.trim()).expect("valid NDJSON event");
        streamed_events.push(ev);
    }
    println!(
        "[E2E LIVE STREAM] received {} events: types={:?}",
        streamed_events.len(),
        streamed_events
            .iter()
            .map(|e| e["type"].as_str().unwrap_or(""))
            .collect::<Vec<_>>()
    );
    assert!(
        streamed_events.iter().any(|e| {
            e["type"] == "progress"
                && e["progress"]["type"] == "ThinkingDelta"
                && e["progress"]["data"]["elapsed_ms"] == 28_000
                && e["progress"]["data"]["subagent"] == "tracer"
        }),
        "NDJSON stream must deliver live subagent ThinkingDelta (28s)"
    );

    // 4. Send a mid-run steering message via HTTP POST `/api/subagents/live/:id/message`
    let enc_tracer = percent_encode_segment(&tracer_id);
    let (msg_status, msg_resp) = http_json(
        addr,
        "POST",
        &format!("/api/subagents/live/{enc_tracer}/message"),
        Some(json!({ "message": "Also inspect auth middleware" })),
    );
    assert!(
        msg_status.contains("200"),
        "message status: {msg_status} {msg_resp}"
    );
    assert_eq!(msg_resp["subagent"]["queuedCount"], 1);
    println!(
        "[E2E STEER] queued steering message -> queuedCount={}",
        msg_resp["subagent"]["queuedCount"]
    );

    // 5. Inspect full detail via GET `/api/subagents/live/:id`
    let (det_status, det_resp) = http_json(
        addr,
        "GET",
        &format!("/api/subagents/live/{enc_tracer}"),
        None,
    );
    assert!(det_status.contains("200"));
    assert_eq!(
        det_resp["subagent"]["queuedMessages"][0],
        "Also inspect auth middleware"
    );
    assert_eq!(
        det_resp["subagent"]["progress"].as_array().unwrap().len(),
        2
    );

    // 6. Stop ONLY `tracer` via POST `/api/subagents/live/:id/stop`, verify `reviewer` keeps running!
    let (stop_status, stop_resp) = http_json(
        addr,
        "POST",
        &format!("/api/subagents/live/{enc_tracer}/stop"),
        None,
    );
    assert!(stop_status.contains("200"));
    assert_eq!(stop_resp["stopped"], true);

    let (list_status, list_resp) = http_json(
        addr,
        "GET",
        &format!("/api/subagents/live?chatId={chat_id}"),
        None,
    );
    assert!(list_status.contains("200"));
    let subs = list_resp["subagents"].as_array().unwrap();
    let tracer_state = subs.iter().find(|s| s["label"] == "tracer").unwrap();
    let reviewer_state = subs.iter().find(|s| s["label"] == "reviewer").unwrap();
    assert_eq!(tracer_state["status"], "cancelled");
    assert_eq!(reviewer_state["status"], "running");
    println!(
        "[E2E INDIVIDUAL STOP] tracer={} | reviewer={} (sibling untouched!)",
        tracer_state["status"], reviewer_state["status"]
    );

    // Clean up sibling & server
    SUBAGENT_MANAGER.stop(&reviewer_id);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn coop_http_routes_crud_starter_roster_and_dm() {
    let addr = free_addr();
    let server = tokio::spawn(async move {
        let _ = mint_core::api_server::start_api_server_on(addr).await;
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    while TcpStream::connect(addr).is_err() {
        assert!(Instant::now() < deadline, "api_server did not bind in time");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // 1. Starter roster via GET /api/coop/agents
    let (status, agents_resp) = http_json(addr, "GET", "/api/coop/agents", None);
    assert!(status.contains("200"), "GET /api/coop/agents: {status}");
    let agents = agents_resp["agents"].as_array().unwrap();
    assert!(agents.len() >= 4, "expected at least 4 starter agents");
    for handle in ["gemini", "claude", "openai", "opencode"] {
        assert!(
            agents.iter().any(|a| a["handle"] == handle),
            "missing starter agent @{handle}"
        );
    }
    let research_agent = agents.iter().find(|a| a["handle"] == "openai").unwrap();
    let research_tools: Vec<String> = research_agent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str().map(ToString::to_string))
        .collect();
    assert!(
        !AgentPermissions::from_tools(Some(&research_tools)).is_write_capable(),
        "OpenAI research starter must stay read-only parallel-safe"
    );
    println!(
        "[E2E CO-OP] starter agents verified ({} agents), OpenAI research read-only parallel-safe=true",
        agents.len()
    );

    // 2. Starter #general room via GET /api/coop/rooms
    let (room_status, rooms_resp) = http_json(addr, "GET", "/api/coop/rooms", None);
    assert!(room_status.contains("200"));
    assert!(
        rooms_resp["rooms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "general")
    );

    // 3. Create custom agent + open 1-on-1 DM + delete test agent cleanly
    let unique = format!(
        "e2e-test-{}",
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    );
    let (create_status, created) = http_json(
        addr,
        "POST",
        "/api/coop/agents",
        Some(json!({
            "handle": unique,
            "name": "E2E Tester",
            "role": "QA",
            "systemPrompt": "Verify endpoints."
        })),
    );
    assert!(
        create_status.contains("200"),
        "create agent: {create_status} {created}"
    );
    let created_id = created["agent"]["id"].as_str().unwrap().to_string();

    let (dm_status, dm_resp) = http_json(
        addr,
        "POST",
        "/api/coop/dm",
        Some(json!({ "agentId": created_id })),
    );
    assert!(dm_status.contains("200"), "open dm: {dm_status} {dm_resp}");
    assert_eq!(dm_resp["room"]["kind"], "dm");
    println!(
        "[E2E CO-OP] created agent '{}' & opened DM room '{}'",
        created["agent"]["handle"], dm_resp["room"]["id"]
    );

    // Clean up test agent so the user's real DB stays completely spotless!
    let (del_status, del_resp) = http_json(
        addr,
        "DELETE",
        &format!("/api/coop/agents/{}", percent_encode_segment(&created_id)),
        None,
    );
    assert!(del_status.contains("200"));
    assert_eq!(del_resp["deleted"], true);

    server.abort();
}
