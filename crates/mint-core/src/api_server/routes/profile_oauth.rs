use super::RequestCtx;
use tokio::net::TcpStream;

use super::super::*;

pub(in crate::api_server) async fn execute(ctx: RequestCtx<'_>, socket: TcpStream) {
    let RequestCtx {
        method,
        route,
        query,
        body,
        request_str: _request_str,
        request_bytes: _request_bytes,
        header_end: _header_end,
        auth_label: _auth_label,
    } = ctx;
    match (method, route) {
        ("GET", "/api/profile") => {
            let key = query_param(query, "key").unwrap_or_default();
            let value = tokio::task::spawn_blocking(move || {
                let mut value = String::new();
                if matches!(key.as_str(), "name" | "preferences")
                    && let Ok(wiki) = crate::WikiStore::open_default()
                    && let Ok(profile) = wiki.read_profile()
                {
                    value = if key == "name" {
                        profile.name
                    } else {
                        profile.preferences
                    };
                }
                if value.trim().is_empty()
                    && let Ok(memory) = MemoryStore::open_default()
                {
                    value = memory.get_profile(&key).unwrap_or(None).unwrap_or_default();
                }
                if value.trim().is_empty() {
                    if let Ok(cfg) = load_config() {
                        if key == "veoModel" {
                            value = crate::media::video_models::active_video_model_for_provider(
                                &cfg, "veo",
                            )
                            .to_string();
                        } else if key == "videoGenProvider" {
                            value = cfg
                                .extra
                                .get("videoGenProvider")
                                .and_then(|v| v.as_str())
                                .unwrap_or("veo")
                                .to_string();
                        }
                    }
                }
                value
            })
            .await
            .unwrap_or_default();
            send_json_response(
                socket,
                "200 OK",
                &serde_json::json!({ "value": value }).to_string(),
            )
            .await;
        }

        ("POST", "/api/profile") => {
            #[derive(Deserialize)]
            struct ProfileRequest {
                key: String,
                value: String,
            }
            if let Ok(req) = serde_json::from_str::<ProfileRequest>(body) {
                let res = tokio::task::spawn_blocking(move || -> Result<(), String> {
                    if matches!(req.key.as_str(), "name" | "preferences") {
                        let wiki = crate::WikiStore::open_default().map_err(|e| e.to_string())?;
                        let cur = wiki.read_profile().unwrap_or_default();
                        if req.key == "name" {
                            wiki.write_profile(&req.value, &cur.preferences)
                                .map_err(|e| e.to_string())?;
                        } else {
                            wiki.write_profile(&cur.name, &req.value)
                                .map_err(|e| e.to_string())?;
                        }
                        return Ok(());
                    }
                    MemoryStore::open_default()
                        .and_then(|memory| memory.set_profile(&req.key, &req.value))
                        .map_err(|e| e.to_string())
                })
                .await;
                if let Ok(Ok(())) = res {
                    send_json_response(socket, "200 OK", "{\"status\":\"ok\"}").await;
                    return;
                }
            }
            send_json_response(
                socket,
                "500 Internal Server Error",
                "{\"status\":\"error\"}",
            )
            .await;
        }

        ("GET", "/api/provider-auth/status") => {
            let statuses = tokio::task::spawn_blocking(|| {
                let config = crate::load_config().unwrap_or_default();
                crate::provider_auth::list_provider_auth_statuses(&config)
            })
            .await
            .unwrap_or_default();
            send_json_response(
                socket,
                "200 OK",
                &serde_json::json!({ "statuses": statuses }).to_string(),
            )
            .await;
            return;
        }

        ("POST", "/api/provider-auth/oauth/start") => {
            #[derive(Deserialize)]
            struct ProviderReq {
                provider: String,
            }
            let Ok(req) = serde_json::from_str::<ProviderReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "ok": false, "error": "Invalid request body" })
                        .to_string(),
                )
                .await;
                return;
            };
            let mut config = tokio::task::spawn_blocking(crate::load_config)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            match crate::provider_auth::start_provider_oauth(&config, &req.provider).await {
                Ok(_rec) => {
                    if req.provider == "gemini" {
                        config.gemini_auth_method = "oauth".into();
                    }
                    let cfg_clone = config.clone();
                    let _ =
                        tokio::task::spawn_blocking(move || crate::save_config(&cfg_clone)).await;
                    let status = crate::provider_auth::provider_auth_status(&config, &req.provider);
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "status": status }).to_string(),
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
            return;
        }

        ("POST", "/api/provider-auth/oauth/begin") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct BeginReq {
                provider: String,
                #[serde(default)]
                open_browser: Option<bool>,
            }
            let Ok(req) = serde_json::from_str::<BeginReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "ok": false, "error": "Invalid request body" })
                        .to_string(),
                )
                .await;
                return;
            };
            let config = tokio::task::spawn_blocking(crate::load_config)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            match crate::provider_auth::begin_provider_oauth_session(
                &config,
                &req.provider,
                req.open_browser.unwrap_or(false),
            )
            .await
            {
                Ok(session) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "session": session }).to_string(),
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
            return;
        }

        ("GET", "/api/provider-auth/oauth/poll") => {
            let session_id = query_param(query, "sessionId").unwrap_or_default();
            if session_id.trim().is_empty() {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "state": "not_found" }).to_string(),
                )
                .await;
                return;
            }
            match crate::provider_auth::poll_provider_oauth_session(&session_id).await {
                crate::provider_auth::OAuthSessionPollResult::Pending { expires_at } => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "state": "pending", "expiresAt": expires_at })
                            .to_string(),
                    )
                    .await;
                }
                crate::provider_auth::OAuthSessionPollResult::Completed { record } => {
                    let provider = record.provider.clone();
                    let status = tokio::task::spawn_blocking(move || {
                        let mut config = crate::load_config().unwrap_or_default();
                        if provider == "gemini" {
                            config.gemini_auth_method = "oauth".into();
                        }
                        let _ = crate::save_config(&config);
                        crate::provider_auth::provider_auth_status(&config, &provider)
                    })
                    .await
                    .ok();
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "state": "completed", "status": status }).to_string(),
                    )
                    .await;
                }
                crate::provider_auth::OAuthSessionPollResult::Failed { error } => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "state": "failed", "error": error }).to_string(),
                    )
                    .await;
                }
                crate::provider_auth::OAuthSessionPollResult::NotFound => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "state": "not_found" }).to_string(),
                    )
                    .await;
                }
            }
            return;
        }

        ("POST", "/api/provider-auth/oauth/complete") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct CompleteReq {
                session_id: String,
                callback_input: String,
            }
            let Ok(req) = serde_json::from_str::<CompleteReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "ok": false, "error": "Invalid request body" })
                        .to_string(),
                )
                .await;
                return;
            };
            match crate::provider_auth::complete_provider_oauth_manual(
                &req.session_id,
                &req.callback_input,
            )
            .await
            {
                Ok(record) => {
                    let provider = record.provider.clone();
                    let status = tokio::task::spawn_blocking(move || {
                        let mut config = crate::load_config().unwrap_or_default();
                        if provider == "gemini" {
                            config.gemini_auth_method = "oauth".into();
                        }
                        let _ = crate::save_config(&config);
                        crate::provider_auth::provider_auth_status(&config, &provider)
                    })
                    .await
                    .ok();
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "status": status }).to_string(),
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
            return;
        }

        ("POST", "/api/provider-auth/refresh") => {
            #[derive(Deserialize)]
            struct ProviderReq {
                provider: String,
            }
            let Ok(req) = serde_json::from_str::<ProviderReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "ok": false, "error": "Invalid request body" })
                        .to_string(),
                )
                .await;
                return;
            };
            let client = crate::HTTP_CLIENT.clone();
            match crate::provider_auth::refresh_provider_oauth_now(&client, &req.provider).await {
                Ok(_rec) => {
                    let prov = req.provider.clone();
                    let status = tokio::task::spawn_blocking(move || {
                        let config = crate::load_config().unwrap_or_default();
                        crate::provider_auth::provider_auth_status(&config, &prov)
                    })
                    .await
                    .ok();
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "status": status }).to_string(),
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
            return;
        }

        ("POST", "/api/provider-auth/disconnect") => {
            #[derive(Deserialize)]
            struct ProviderReq {
                provider: String,
            }
            let Ok(req) = serde_json::from_str::<ProviderReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "ok": false, "error": "Invalid request body" })
                        .to_string(),
                )
                .await;
                return;
            };
            let client = crate::HTTP_CLIENT.clone();
            let revoke_res =
                crate::provider_auth::disconnect_and_revoke_provider_oauth(&client, &req.provider)
                    .await;
            let prov = req.provider.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(mut config) = crate::load_config() {
                    if prov == "openai" && config.openai_auth_method == "oauth" {
                        config.openai_auth_method = "api_key".into();
                        let _ = crate::save_config(&config);
                    } else if prov == "gemini" && config.gemini_auth_method == "oauth" {
                        config.gemini_auth_method = "api_key".into();
                        let _ = crate::save_config(&config);
                    }
                }
            })
            .await;
            match revoke_res {
                Ok(result) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "result": result }).to_string(),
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
            return;
        }

        ("GET", "/api/provider-auth/usage") => {
            let force_refresh = query_param(query, "refresh")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            let config = tokio::task::spawn_blocking(crate::load_config)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            let report = crate::provider_usage::fetch_provider_usage(&config, force_refresh).await;
            send_json_response(
                socket,
                "200 OK",
                &serde_json::to_string(&report)
                    .unwrap_or_else(|_| "{\"providers\":[],\"fetchedAt\":0}".into()),
            )
            .await;
            return;
        }

        ("GET", "/api/provider-auth/analytics") => {
            let days = query_param(query, "days")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(30);
            let provider = query_param(query, "provider").filter(|s| !s.trim().is_empty());
            let report = tokio::task::spawn_blocking(move || {
                crate::provider_usage::get_usage_analytics(days, provider.as_deref())
            })
            .await
            .unwrap_or_else(|_| crate::provider_usage::get_usage_analytics(days, None));
            send_json_response(
                socket,
                "200 OK",
                &serde_json::to_string(&report).unwrap_or_else(|_| "{}".into()),
            )
            .await;
            return;
        }

        ("POST", "/api/provider-auth/test") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct ProviderTestReq {
                provider: String,
                #[serde(default)]
                auth_method: Option<String>,
            }
            let Ok(req) = serde_json::from_str::<ProviderTestReq>(body) else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    &serde_json::json!({ "ok": false, "detail": "Invalid request body" })
                        .to_string(),
                )
                .await;
                return;
            };
            let config = tokio::task::spawn_blocking(crate::load_config)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            let result = crate::provider_auth::test_provider_connection(
                &config,
                &req.provider,
                req.auth_method.as_deref(),
            )
            .await;
            send_json_response(
                socket,
                "200 OK",
                &serde_json::to_string(&result).unwrap_or_else(|_| "{\"ok\":false}".into()),
            )
            .await;
            return;
        }

        _ => unreachable!(
            "api_server routed an unhandled route into routes::profile_oauth::execute: {method} {route}"
        ),
    }
}
