//! HTTP & NDJSON live endpoints for interactive/background subagent sessions (`/api/subagents/live*`, `/api/subagents/stream`).

use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

use crate::api_server::routes::RequestCtx;
use crate::api_server::{percent_decode, query_param, send_json_response};
use crate::load_config;
use crate::swarm::{SUBAGENT_MANAGER, SubagentLiveEvent};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendMessageBody {
    message: String,
    #[serde(default)]
    sender: Option<String>,
}

pub(in crate::api_server) async fn execute(ctx: RequestCtx<'_>, socket: TcpStream) {
    let RequestCtx {
        method,
        route,
        query,
        body,
        ..
    } = ctx;

    // GET /api/subagents/stream?chatId=...
    if route == "/api/subagents/stream" && method == "GET" {
        let chat_id = query_param(query, "chatId").unwrap_or_default();
        handle_stream(socket, chat_id).await;
        return;
    }

    // GET /api/subagents/live?chatId=...
    if route == "/api/subagents/live" && method == "GET" {
        let chat_id = query_param(query, "chatId").unwrap_or_default();
        let subagents = SUBAGENT_MANAGER.list_for_chat(&chat_id);
        send_json_response(
            socket,
            "200 OK",
            &serde_json::json!({ "subagents": subagents }).to_string(),
        )
        .await;
        return;
    }

    if let Some(rest) = route.strip_prefix("/api/subagents/live/") {
        // POST /api/subagents/live/:id/stop
        if let Some(raw_id) = rest.strip_suffix("/stop")
            && method == "POST"
        {
            let subagent_id = percent_decode(raw_id);
            let stopped = SUBAGENT_MANAGER.stop(&subagent_id);
            send_json_response(
                socket,
                "200 OK",
                &serde_json::json!({ "stopped": stopped }).to_string(),
            )
            .await;
            return;
        }

        // POST /api/subagents/live/:id/message
        if let Some(raw_id) = rest.strip_suffix("/message")
            && method == "POST"
        {
            let subagent_id = percent_decode(raw_id);
            let req = match serde_json::from_str::<SendMessageBody>(body) {
                Ok(v) => v,
                Err(e) => {
                    send_error(
                        socket,
                        "400 Bad Request",
                        &format!("Invalid message body: {e}"),
                    )
                    .await;
                    return;
                }
            };
            let cfg = match load_config() {
                Ok(c) => c,
                Err(e) => {
                    send_error(socket, "500 Internal Server Error", &e.to_string()).await;
                    return;
                }
            };
            let sender = req.sender.as_deref().unwrap_or("user");
            match SUBAGENT_MANAGER.send_message(&subagent_id, sender, &req.message, &cfg) {
                Ok(subagent) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "subagent": subagent }).to_string(),
                    )
                    .await;
                }
                Err(e) => send_error(socket, "400 Bad Request", &e).await,
            }
            return;
        }

        // GET /api/subagents/live/:id
        if !rest.contains('/') && method == "GET" {
            let subagent_id = percent_decode(rest);
            match SUBAGENT_MANAGER.get(&subagent_id) {
                Some(detail) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "subagent": detail }).to_string(),
                    )
                    .await;
                }
                None => send_error(socket, "404 Not Found", "Subagent session not found").await,
            }
            return;
        }
    }

    send_error(socket, "404 Not Found", "Subagent live route not found").await;
}

fn event_parent_chat_id(event: &SubagentLiveEvent) -> &str {
    match event {
        SubagentLiveEvent::Started { parent_chat_id, .. }
        | SubagentLiveEvent::Progress { parent_chat_id, .. }
        | SubagentLiveEvent::MessageAdded { parent_chat_id, .. }
        | SubagentLiveEvent::StatusChanged { parent_chat_id, .. }
        | SubagentLiveEvent::Completed { parent_chat_id, .. } => parent_chat_id,
    }
}

async fn handle_stream(mut socket: TcpStream, chat_id: String) {
    let headers = "HTTP/1.1 200 OK\r\n\
                   Access-Control-Allow-Origin: *\r\n\
                   Access-Control-Allow-Headers: Content-Type, Authorization\r\n\
                   Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
                   Content-Type: application/x-ndjson\r\n\
                   Cache-Control: no-cache\r\n\
                   Connection: close\r\n\r\n";
    // Subscribe first, so a client that has the headers misses no later event.
    let mut rx = SUBAGENT_MANAGER.subscribe();
    if socket.write_all(headers.as_bytes()).await.is_err() {
        return;
    }
    let _ = socket.flush().await;

    let mut keepalive = tokio::time::interval(std::time::Duration::from_secs(20));
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = keepalive.tick() => {
                if socket.write_all(b"\n").await.is_err() || socket.flush().await.is_err() {
                    break;
                }
            }
            recv = rx.recv() => {
                match recv {
                    Ok(event) => {
                        if !chat_id.is_empty() && event_parent_chat_id(&event) != chat_id {
                            continue;
                        }
                        if let Ok(line) = serde_json::to_string(&event) {
                            if socket.write_all(line.as_bytes()).await.is_err()
                                || socket.write_all(b"\n").await.is_err()
                                || socket.flush().await.is_err()
                            {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn send_error(socket: TcpStream, status: &str, msg: &str) {
    send_json_response(
        socket,
        status,
        &serde_json::json!({ "error": msg }).to_string(),
    )
    .await;
}
