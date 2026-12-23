use serde::Deserialize;
use tokio::net::TcpStream;

use super::super::*;
use super::RequestCtx;

pub(in crate::api_server) async fn execute(ctx: RequestCtx<'_>, socket: TcpStream) {
    let RequestCtx {
        method,
        route,
        query,
        body,
        ..
    } = ctx;

    match (method, route) {
        ("GET", "/api/wiki/overview") => {
            let workspace = query_param(query, "workspace").filter(|w| !w.trim().is_empty());
            let res = tokio::task::spawn_blocking(move || {
                let wiki = crate::WikiStore::open_default()?;
                wiki.overview(workspace.as_deref())
            })
            .await;
            match res {
                Ok(Ok(overview)) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::to_string(&overview).unwrap_or_else(|_| "{}".into()),
                    )
                    .await;
                }
                Ok(Err(e)) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
            }
        }

        ("GET", "/api/wiki/page") => {
            let Some(path) = query_param(query, "path").filter(|p| !p.trim().is_empty()) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "error": "Missing path parameter" }).to_string(),
                )
                .await;
                return;
            };
            let workspace = query_param(query, "workspace").filter(|w| !w.trim().is_empty());
            let res = tokio::task::spawn_blocking(move || {
                let wiki = crate::WikiStore::open_default()?;
                wiki.read_page(&path, workspace.as_deref())
            })
            .await;
            match res {
                Ok(Ok(page)) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::to_string(&page).unwrap_or_else(|_| "{}".into()),
                    )
                    .await;
                }
                Ok(Err(crate::WikiError::NotFound(msg))) => {
                    send_json_response(
                        socket,
                        "404 Not Found",
                        &serde_json::json!({ "error": msg }).to_string(),
                    )
                    .await;
                }
                Ok(Err(e)) => {
                    send_json_response(
                        socket,
                        "400 Bad Request",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
            }
        }

        ("POST", "/api/wiki/page") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct WritePageReq {
                path: String,
                #[serde(default)]
                title: String,
                #[serde(default)]
                tags: Vec<String>,
                #[serde(default)]
                summary: String,
                #[serde(default)]
                body: String,
                #[serde(default)]
                raw_content: Option<String>,
            }
            let Ok(req) = serde_json::from_str::<WritePageReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "error": "Invalid JSON body" }).to_string(),
                )
                .await;
                return;
            };
            let res = tokio::task::spawn_blocking(move || {
                let wiki = crate::WikiStore::open_default()?;
                if let Some(raw) = req.raw_content {
                    wiki.write_raw_page(&req.path, &raw)
                } else {
                    wiki.write_page(
                        &req.path,
                        &req.title,
                        &req.tags,
                        &req.summary,
                        &req.body,
                        "edit",
                    )
                }
            })
            .await;
            match res {
                Ok(Ok(page)) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::to_string(&page).unwrap_or_else(|_| "{}".into()),
                    )
                    .await;
                }
                Ok(Err(e)) => {
                    send_json_response(
                        socket,
                        "400 Bad Request",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
            }
        }

        ("DELETE", "/api/wiki/page") => {
            let Some(path) = query_param(query, "path").filter(|p| !p.trim().is_empty()) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "error": "Missing path parameter" }).to_string(),
                )
                .await;
                return;
            };
            let res = tokio::task::spawn_blocking(move || {
                let wiki = crate::WikiStore::open_default()?;
                wiki.delete_page(&path)
            })
            .await;
            match res {
                Ok(Ok(())) => {
                    send_json_response(socket, "200 OK", "{\"status\":\"ok\"}").await;
                }
                Ok(Err(e)) => {
                    send_json_response(
                        socket,
                        "400 Bad Request",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
            }
        }

        ("POST", "/api/wiki/profile") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct ProfileReq {
                name: String,
                preferences: String,
            }
            let Ok(req) = serde_json::from_str::<ProfileReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "error": "Invalid JSON body" }).to_string(),
                )
                .await;
                return;
            };
            let res = tokio::task::spawn_blocking(move || {
                let wiki = crate::WikiStore::open_default()?;
                wiki.write_profile(&req.name, &req.preferences)
            })
            .await;
            match res {
                Ok(Ok(profile)) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::to_string(&profile).unwrap_or_else(|_| "{}".into()),
                    )
                    .await;
                }
                Ok(Err(e)) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
            }
        }

        ("POST", "/api/wiki/ingest") => {
            #[derive(Deserialize, Default)]
            #[serde(rename_all = "camelCase")]
            struct IngestReq {
                #[serde(default)]
                workspace: Option<String>,
                #[serde(default)]
                source_path: Option<String>,
            }
            let req = serde_json::from_str::<IngestReq>(body).unwrap_or_default();
            let config = crate::load_config().unwrap_or_default();
            let result = if let Some(src) =
                req.source_path.as_deref().filter(|s| !s.trim().is_empty())
            {
                crate::orchestration::ingest_wiki_source(
                    &config,
                    req.workspace.as_deref(),
                    std::path::Path::new(src),
                )
                .await
            } else {
                crate::orchestration::compile_wiki_inbox(&config, req.workspace.as_deref()).await
            };
            match result {
                Ok(report) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "report": report }).to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
            }
        }

        ("POST", "/api/wiki/lint") => {
            #[derive(Deserialize, Default)]
            #[serde(rename_all = "camelCase")]
            struct LintReq {
                #[serde(default)]
                workspace: Option<String>,
            }
            let req = serde_json::from_str::<LintReq>(body).unwrap_or_default();
            let config = crate::load_config().unwrap_or_default();
            match crate::orchestration::run_wiki_lint(&config, req.workspace.as_deref()).await {
                Ok(report) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "report": report }).to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    send_json_response(
                        socket,
                        "500 Internal Server Error",
                        &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
            }
        }

        ("POST", "/api/wiki/promote") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct PromoteReq {
                inbox_id: String,
                #[serde(default)]
                workspace: Option<String>,
            }
            let Ok(req) = serde_json::from_str::<PromoteReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "error": "Invalid JSON body" }).to_string(),
                )
                .await;
                return;
            };
            let config = crate::load_config().unwrap_or_default();
            match crate::orchestration::promote_wiki_inbox_item(
                &config,
                req.workspace.as_deref(),
                &req.inbox_id,
            )
            .await
            {
                Ok(report) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "report": report }).to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    send_json_response(
                        socket,
                        "400 Bad Request",
                        &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
                    )
                    .await;
                }
            }
        }

        _ => {
            send_json_response(
                socket,
                "404 Not Found",
                "{\"error\":\"Unknown wiki route\"}",
            )
            .await;
        }
    }
}
