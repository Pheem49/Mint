use super::super::*;
use super::RequestCtx;
use std::path::Path;
use tokio::net::TcpStream;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitRequest {
    workspace: String,
    message: String,
    #[serde(default)]
    push: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct PushRequest {
    workspace: String,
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

    if ctx.route == "/api/git/commit-message" && ctx.method == "GET" {
        let workspace = ctx
            .query
            .split('&')
            .find_map(|part| part.strip_prefix("workspace="))
            .map(percent_decode)
            .unwrap_or_default();
        let path = match crate::assert_path_capability(
            Path::new(&workspace),
            crate::Capability::Read,
            &config,
        ) {
            Ok(p) => p,
            Err(_) => {
                send_json_response(
                    socket,
                    "403 Forbidden",
                    "{\"message\":\"Workspace access denied\"}",
                )
                .await;
                return;
            }
        };
        let res = tokio::task::spawn_blocking(move || {
            let msg = crate::generate_commit_message(&path, None)?;
            let branch = crate::get_current_branch(&path).unwrap_or_else(|| "HEAD".to_string());
            Ok::<_, String>((msg, branch))
        })
        .await;
        match res {
            Ok(Ok((message, branch))) => {
                send_json_response(
                    socket,
                    "200 OK",
                    &json!({ "message": message, "branch": branch }).to_string(),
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

    if ctx.route == "/api/git/commit" && ctx.method == "POST" {
        let payload: CommitRequest = match serde_json::from_str(ctx.body) {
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
        let path = match crate::assert_path_capability(
            Path::new(&payload.workspace),
            crate::Capability::Write,
            &config,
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
        let msg = payload.message;
        let push = payload.push;
        let res =
            tokio::task::spawn_blocking(move || crate::commit_workspace(&path, &msg, push)).await;
        match res {
            Ok(Ok(outcome)) => {
                send_json_response(socket, "200 OK", &json!(outcome).to_string()).await;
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

    if ctx.route == "/api/git/push" && ctx.method == "POST" {
        let payload: PushRequest = match serde_json::from_str(ctx.body) {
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
        let path = match crate::assert_path_capability(
            Path::new(&payload.workspace),
            crate::Capability::Write,
            &config,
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
        let res = tokio::task::spawn_blocking(move || crate::push_workspace(&path)).await;
        match res {
            Ok(Ok(outcome)) => {
                send_json_response(socket, "200 OK", &json!(outcome).to_string()).await;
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

    send_json_response(socket, "404 Not Found", "{\"message\":\"Not Found\"}").await;
}
