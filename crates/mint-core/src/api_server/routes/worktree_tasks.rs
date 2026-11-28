use super::super::*;
use super::RequestCtx;
use std::path::Path;
use tokio::net::TcpStream;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartWorktreeTaskRequest {
    workspace: String,
    prompt: String,
    base_branch: Option<String>,
}

pub(in crate::api_server) async fn execute(ctx: RequestCtx<'_>, socket: TcpStream) {
    if let Err(message) = background_request_owner(ctx.request_str) {
        send_json_response(
            socket,
            "401 Unauthorized",
            &json!({"message": message}).to_string(),
        )
        .await;
        return;
    }
    let config = match load_config() {
        Ok(config) => config,
        Err(error) => {
            send_json_response(
                socket,
                "500 Internal Server Error",
                &json!({"message": error.to_string()}).to_string(),
            )
            .await;
            return;
        }
    };
    execute_for(ctx, socket, &config).await;
}

async fn execute_for(ctx: RequestCtx<'_>, socket: TcpStream, config: &MintConfig) {
    if ctx.route == "/api/worktree-tasks" && ctx.method == "GET" {
        let workspace = ctx
            .query
            .split('&')
            .find_map(|part| part.strip_prefix("workspace="))
            .map(percent_decode)
            .filter(|s| !s.trim().is_empty());

        let resolved_ws = if let Some(path) = workspace.as_deref() {
            match crate::assert_path_capability(Path::new(path), crate::Capability::Read, config) {
                Ok(p) => Some(p),
                Err(_) => {
                    send_json_response(
                        socket,
                        "403 Forbidden",
                        "{\"message\":\"Workspace access denied\"}",
                    )
                    .await;
                    return;
                }
            }
        } else {
            None
        };

        let tasks =
            tokio::task::spawn_blocking(move || crate::list_worktree_tasks(resolved_ws.as_deref()))
                .await;
        match tasks {
            Ok(Ok(items)) => {
                send_json_response(socket, "200 OK", &json!({ "tasks": items }).to_string()).await;
            }
            Ok(Err(err)) => {
                send_json_response(
                    socket,
                    "500 Internal Server Error",
                    &json!({"message": err}).to_string(),
                )
                .await;
            }
            Err(err) => {
                send_json_response(
                    socket,
                    "500 Internal Server Error",
                    &json!({"message": err.to_string()}).to_string(),
                )
                .await;
            }
        }
        return;
    }

    if ctx.route == "/api/worktree-tasks" && ctx.method == "POST" {
        let payload: StartWorktreeTaskRequest = match serde_json::from_str(ctx.body) {
            Ok(p) => p,
            Err(err) => {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &json!({"message": format!("Invalid request: {err}")}).to_string(),
                )
                .await;
                return;
            }
        };
        let workspace = match crate::assert_path_capability(
            Path::new(&payload.workspace),
            crate::Capability::Write,
            config,
        ) {
            Ok(p) => p,
            Err(_) => {
                send_json_response(
                    socket,
                    "403 Forbidden",
                    "{\"message\":\"Workspace write access denied\"}",
                )
                .await;
                return;
            }
        };
        let cfg = config.clone();
        let prompt = payload.prompt;
        let base_branch = payload.base_branch;
        let res = tokio::task::spawn_blocking(move || {
            crate::start_worktree_task(&workspace, &prompt, &cfg, base_branch.as_deref())
        })
        .await;
        match res {
            Ok(Ok(task)) => {
                send_json_response(socket, "201 Created", &json!({ "task": task }).to_string())
                    .await;
            }
            Ok(Err(err)) => {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &json!({"message": err}).to_string(),
                )
                .await;
            }
            Err(err) => {
                send_json_response(
                    socket,
                    "500 Internal Server Error",
                    &json!({"message": err.to_string()}).to_string(),
                )
                .await;
            }
        }
        return;
    }

    if let Some(rest) = ctx.route.strip_prefix("/api/worktree-tasks/") {
        if let Some(id) = rest.strip_suffix("/diff")
            && ctx.method == "GET"
        {
            let task_id = percent_decode(id);
            let res =
                tokio::task::spawn_blocking(move || crate::get_worktree_task_diff(&task_id)).await;
            match res {
                Ok(Ok(changes)) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &json!({ "changes": changes }).to_string(),
                    )
                    .await;
                }
                Ok(Err(err)) => {
                    send_json_response(
                        socket,
                        "404 Not Found",
                        &json!({"message": err}).to_string(),
                    )
                    .await;
                }
                Err(err) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &json!({"message": err.to_string()}).to_string(),
                    )
                    .await;
                }
            }
            return;
        }

        if let Some(id) = rest.strip_suffix("/merge")
            && ctx.method == "POST"
        {
            let task_id = percent_decode(id);
            let res =
                tokio::task::spawn_blocking(move || crate::merge_worktree_task(&task_id)).await;
            match res {
                Ok(Ok(outcome)) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &json!({ "outcome": outcome }).to_string(),
                    )
                    .await;
                }
                Ok(Err(err)) => {
                    send_json_response(
                        socket,
                        "409 Conflict",
                        &json!({"message": err}).to_string(),
                    )
                    .await;
                }
                Err(err) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &json!({"message": err.to_string()}).to_string(),
                    )
                    .await;
                }
            }
            return;
        }

        if let Some(id) = rest.strip_suffix("/discard")
            && ctx.method == "POST"
        {
            let task_id = percent_decode(id);
            let res =
                tokio::task::spawn_blocking(move || crate::discard_worktree_task(&task_id)).await;
            match res {
                Ok(Ok(())) => {
                    send_json_response(socket, "200 OK", "{\"ok\":true}").await;
                }
                Ok(Err(err)) => {
                    send_json_response(
                        socket,
                        "400 Bad Request",
                        &json!({"message": err}).to_string(),
                    )
                    .await;
                }
                Err(err) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &json!({"message": err.to_string()}).to_string(),
                    )
                    .await;
                }
            }
            return;
        }

        if let Some(id) = rest.strip_suffix("/cancel")
            && ctx.method == "POST"
        {
            let task_id = percent_decode(id);
            let res =
                tokio::task::spawn_blocking(move || crate::cancel_worktree_task(&task_id)).await;
            match res {
                Ok(Ok(cancelled)) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &json!({ "cancelled": cancelled }).to_string(),
                    )
                    .await;
                }
                Ok(Err(err)) => {
                    send_json_response(
                        socket,
                        "400 Bad Request",
                        &json!({"message": err}).to_string(),
                    )
                    .await;
                }
                Err(err) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &json!({"message": err.to_string()}).to_string(),
                    )
                    .await;
                }
            }
            return;
        }
    }

    send_json_response(socket, "404 Not Found", "{\"message\":\"Not Found\"}").await;
}
