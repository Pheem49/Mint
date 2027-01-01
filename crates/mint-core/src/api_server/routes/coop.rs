//! HTTP / NDJSON routes for the Co-op multi-agent workspace (`/api/coop/*`).

use std::path::PathBuf;
use std::sync::Arc;

use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

use crate::api_server::routes::RequestCtx;
use crate::api_server::{percent_decode, query_param, send_json_response};
use crate::coop::{
    CoopAgentDraft, CoopEvent, CoopRoomDraft, CoopStore, CoopTurnRequest, coop_room_chat_id,
    run_coop_turn,
};
use crate::load_config;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportSubagentBody {
    name: String,
    workspace_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenDmBody {
    agent_id: String,
    workspace_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StreamMessageBody {
    prompt: String,
    #[serde(default)]
    session_id: Option<String>,
    workspace_path: Option<String>,
    user_name: Option<String>,
    #[serde(default)]
    fast_mode: bool,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct SessionTitleBody {
    #[serde(default)]
    title: Option<String>,
}

pub(in crate::api_server) async fn execute(ctx: RequestCtx<'_>, socket: TcpStream) {
    let RequestCtx {
        method,
        route,
        query,
        body,
        ..
    } = ctx;

    let store = match CoopStore::open_default() {
        Ok(s) => s,
        Err(e) => {
            send_json_response(
                socket,
                "500 Internal Server Error",
                &serde_json::json!({ "error": e.to_string() }).to_string(),
            )
            .await;
            return;
        }
    };

    // ── Agents ──
    if route == "/api/coop/agents" {
        match method {
            "GET" => match store.list_agents() {
                Ok(agents) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "agents": agents }).to_string(),
                    )
                    .await;
                }
                Err(e) => send_error(socket, "500 Internal Server Error", &e.to_string()).await,
            },
            "POST" | "PUT" => match serde_json::from_str::<CoopAgentDraft>(body) {
                Ok(draft) => match store.save_agent(&draft) {
                    Ok(agent) => {
                        send_json_response(
                            socket,
                            "200 OK",
                            &serde_json::json!({ "agent": agent }).to_string(),
                        )
                        .await;
                    }
                    Err(e) => send_error(socket, "400 Bad Request", &e.to_string()).await,
                },
                Err(e) => {
                    send_error(
                        socket,
                        "400 Bad Request",
                        &format!("Invalid agent payload: {e}"),
                    )
                    .await
                }
            },
            _ => send_error(socket, "405 Method Not Allowed", "Method not allowed").await,
        }
        return;
    }

    if route == "/api/coop/agents/import-subagent" && method == "POST" {
        match serde_json::from_str::<ImportSubagentBody>(body) {
            Ok(req) => {
                let ws = req
                    .workspace_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from);
                match store.import_subagent(&req.name, ws.as_deref()) {
                    Ok(agent) => {
                        send_json_response(
                            socket,
                            "200 OK",
                            &serde_json::json!({ "agent": agent }).to_string(),
                        )
                        .await;
                    }
                    Err(e) => send_error(socket, "400 Bad Request", &e.to_string()).await,
                }
            }
            Err(e) => {
                send_error(
                    socket,
                    "400 Bad Request",
                    &format!("Invalid import payload: {e}"),
                )
                .await
            }
        }
        return;
    }

    if let Some(raw_id) = route.strip_prefix("/api/coop/agents/")
        && !raw_id.contains('/')
        && method == "DELETE"
    {
        let agent_id = percent_decode(raw_id);
        match store.delete_agent(&agent_id) {
            Ok(deleted) => {
                send_json_response(
                    socket,
                    "200 OK",
                    &serde_json::json!({ "deleted": deleted }).to_string(),
                )
                .await;
            }
            Err(e) => send_error(socket, "500 Internal Server Error", &e.to_string()).await,
        }
        return;
    }

    // ── Rooms & DMs ──
    if route == "/api/coop/rooms" {
        match method {
            "GET" => match store.list_rooms() {
                Ok(rooms) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "rooms": rooms }).to_string(),
                    )
                    .await;
                }
                Err(e) => send_error(socket, "500 Internal Server Error", &e.to_string()).await,
            },
            "POST" | "PUT" => match serde_json::from_str::<CoopRoomDraft>(body) {
                Ok(draft) => match store.save_room(&draft) {
                    Ok(room) => {
                        send_json_response(
                            socket,
                            "200 OK",
                            &serde_json::json!({ "room": room }).to_string(),
                        )
                        .await;
                    }
                    Err(e) => send_error(socket, "400 Bad Request", &e.to_string()).await,
                },
                Err(e) => {
                    send_error(
                        socket,
                        "400 Bad Request",
                        &format!("Invalid room payload: {e}"),
                    )
                    .await
                }
            },
            _ => send_error(socket, "405 Method Not Allowed", "Method not allowed").await,
        }
        return;
    }

    if route == "/api/coop/dm" && method == "POST" {
        match serde_json::from_str::<OpenDmBody>(body) {
            Ok(req) => {
                match store.get_or_create_dm_room(&req.agent_id, req.workspace_path.as_deref()) {
                    Ok(room) => {
                        send_json_response(
                            socket,
                            "200 OK",
                            &serde_json::json!({ "room": room }).to_string(),
                        )
                        .await;
                    }
                    Err(e) => send_error(socket, "400 Bad Request", &e.to_string()).await,
                }
            }
            Err(e) => {
                send_error(
                    socket,
                    "400 Bad Request",
                    &format!("Invalid DM payload: {e}"),
                )
                .await
            }
        }
        return;
    }

    // ── Room Sessions (rename / delete by session id) ──
    if let Some(raw_id) = route.strip_prefix("/api/coop/sessions/")
        && !raw_id.contains('/')
    {
        let session_id = percent_decode(raw_id);
        match method {
            "PATCH" | "PUT" => match serde_json::from_str::<SessionTitleBody>(body) {
                Ok(req) => {
                    let title = req.title.unwrap_or_default();
                    match store.rename_session(&session_id, &title) {
                        Ok(session) => {
                            send_json_response(
                                socket,
                                "200 OK",
                                &serde_json::json!({ "session": session }).to_string(),
                            )
                            .await;
                        }
                        Err(e) => send_error(socket, "400 Bad Request", &e.to_string()).await,
                    }
                }
                Err(e) => {
                    send_error(
                        socket,
                        "400 Bad Request",
                        &format!("Invalid session payload: {e}"),
                    )
                    .await
                }
            },
            "DELETE" => match store.delete_session(&session_id) {
                Ok(deleted) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "deleted": deleted }).to_string(),
                    )
                    .await;
                }
                Err(e) => send_error(socket, "500 Internal Server Error", &e.to_string()).await,
            },
            _ => send_error(socket, "405 Method Not Allowed", "Method not allowed").await,
        }
        return;
    }

    if let Some(rest) = route.strip_prefix("/api/coop/rooms/") {
        if let Some(raw_id) = rest.strip_suffix("/sessions")
            && !raw_id.contains('/')
        {
            let room_id = percent_decode(raw_id);
            match method {
                "GET" => match store.ensure_default_session(&room_id) {
                    Ok(_) => match store.list_sessions(&room_id) {
                        Ok(sessions) => {
                            send_json_response(
                                socket,
                                "200 OK",
                                &serde_json::json!({ "sessions": sessions }).to_string(),
                            )
                            .await;
                        }
                        Err(e) => {
                            send_error(socket, "500 Internal Server Error", &e.to_string()).await
                        }
                    },
                    Err(e) => {
                        let status = if e.to_string().contains("not found") {
                            "404 Not Found"
                        } else {
                            "500 Internal Server Error"
                        };
                        send_error(socket, status, &e.to_string()).await;
                    }
                },
                "POST" => {
                    let title = serde_json::from_str::<SessionTitleBody>(body)
                        .ok()
                        .and_then(|b| b.title);
                    match store.create_session(&room_id, title.as_deref()) {
                        Ok(session) => {
                            send_json_response(
                                socket,
                                "200 OK",
                                &serde_json::json!({ "session": session }).to_string(),
                            )
                            .await;
                        }
                        Err(e) => send_error(socket, "400 Bad Request", &e.to_string()).await,
                    }
                }
                _ => send_error(socket, "405 Method Not Allowed", "Method not allowed").await,
            }
            return;
        }

        if let Some(raw_id) = rest.strip_suffix("/messages")
            && !raw_id.contains('/')
            && method == "GET"
        {
            let room_id = percent_decode(raw_id);
            let limit = query_param(query, "limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(100);
            let session_id = query_param(query, "sessionId").map(|v| percent_decode(&v));
            match store.list_messages_for_session(&room_id, session_id.as_deref(), limit) {
                Ok(messages) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "messages": messages }).to_string(),
                    )
                    .await;
                }
                Err(e) => send_error(socket, "500 Internal Server Error", &e.to_string()).await,
            }
            return;
        }

        if let Some(raw_id) = rest.strip_suffix("/cancel")
            && !raw_id.contains('/')
            && method == "POST"
        {
            let room_id = percent_decode(raw_id);
            let chat_id = coop_room_chat_id(&room_id);
            let cancelled = crate::cancel_agent(&chat_id);
            send_json_response(
                socket,
                "200 OK",
                &serde_json::json!({ "cancelled": cancelled }).to_string(),
            )
            .await;
            return;
        }

        if let Some(raw_id) = rest.strip_suffix("/stream")
            && !raw_id.contains('/')
            && method == "POST"
        {
            let room_id = percent_decode(raw_id);
            let req = match serde_json::from_str::<StreamMessageBody>(body) {
                Ok(r) => r,
                Err(e) => {
                    send_error(
                        socket,
                        "400 Bad Request",
                        &format!("Invalid stream payload: {e}"),
                    )
                    .await;
                    return;
                }
            };
            handle_stream_turn(socket, store, room_id, req).await;
            return;
        }

        if !rest.contains('/') && method == "DELETE" {
            let room_id = percent_decode(rest);
            let _ = crate::cancel_agent(&coop_room_chat_id(&room_id));
            match store.delete_room(&room_id) {
                Ok(deleted) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "deleted": deleted }).to_string(),
                    )
                    .await;
                }
                Err(e) => send_error(socket, "500 Internal Server Error", &e.to_string()).await,
            }
            return;
        }
    }

    send_error(socket, "404 Not Found", "Co-op route not found").await;
}

async fn handle_stream_turn(
    mut socket: TcpStream,
    store: CoopStore,
    room_id: String,
    body: StreamMessageBody,
) {
    let config = match load_config() {
        Ok(c) => c,
        Err(e) => {
            send_error(socket, "500 Internal Server Error", &e.to_string()).await;
            return;
        }
    };

    let headers = "HTTP/1.1 200 OK\r\n\
                   Access-Control-Allow-Origin: *\r\n\
                   Access-Control-Allow-Headers: Content-Type, Authorization\r\n\
                   Access-Control-Allow-Methods: GET, POST, PUT, DELETE, OPTIONS\r\n\
                   Content-Type: application/x-ndjson\r\n\
                   Cache-Control: no-cache\r\n\
                   Connection: close\r\n\r\n";
    if socket.write_all(headers.as_bytes()).await.is_err() {
        return;
    }
    let _ = socket.flush().await;

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let emit_tx = tx.clone();
    let emit = Arc::new(move |event: CoopEvent| {
        if let Ok(line) = serde_json::to_string(&event) {
            let _ = emit_tx.send(line);
        }
    });

    let approve_emit = emit.clone();
    let approve_room = room_id.clone();
    let approve_root =
        crate::coop::coop_workspace_root(&store, &room_id, body.workspace_path.as_deref());
    let policy = crate::approval_policy::ApprovalPolicy::new(
        &config,
        &approve_root,
        &coop_room_chat_id(&room_id),
    );
    let approve = Arc::new(
        move |agent: &crate::coop::CoopAgent,
              run_id: &str,
              approval: &crate::orchestration::AgentApproval| {
            let emit_ref = approve_emit.clone();
            let room_copy = approve_room.clone();
            let agent_id = agent.id.clone();
            let agent_name = agent.name.clone();
            let run_copy = run_id.to_string();
            let approval_copy = approval.clone();
            let remember = crate::approval_policy::remember_option(approval, &approve_root);
            let ask_reason = crate::approval_policy::ask_reason(approval, &approve_root);
            crate::approval_policy::answer(Some(&policy), approval, |_| {
                crate::PENDING_APPROVALS.request_blocking(move |token| {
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

    let turn_req = CoopTurnRequest {
        room_id: room_id.clone(),
        session_id: body.session_id,
        prompt: body.prompt,
        workspace_path: body.workspace_path,
        user_name: body.user_name,
        fast_mode: body.fast_mode,
    };

    let err_emit = emit.clone();
    let err_room = room_id.clone();
    tokio::spawn(async move {
        let res = run_coop_turn(&config, &store, turn_req, approve, emit).await;
        if let Err(err) = res {
            err_emit(CoopEvent::Error {
                run_id: None,
                room_id: err_room,
                message: err,
            });
        }
        drop(tx);
    });

    while let Some(line) = rx.recv().await {
        if socket.write_all(line.as_bytes()).await.is_err()
            || socket.write_all(b"\n").await.is_err()
            || socket.flush().await.is_err()
        {
            break;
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
