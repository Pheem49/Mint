use super::RequestCtx;
use tokio::net::TcpStream;

use super::super::*;

pub(in crate::api_server) async fn execute(ctx: RequestCtx<'_>, mut socket: TcpStream) {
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
                if let Ok(memory) = MemoryStore::open_default() {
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
                let res = tokio::task::spawn_blocking(move || {
                    MemoryStore::open_default()
                        .map(|memory| memory.set_profile(&req.key, &req.value))
                })
                .await;
                if let Ok(Ok(Ok(()))) = res {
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

        ("GET", "/api/oauth/start") => {
            let provider = query_param(query, "provider").unwrap_or_else(|| "google".to_string());
            let redirect_uri = format!("http://localhost:3000/api/oauth/callback");
            let config = tokio::task::spawn_blocking(crate::load_config)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();

            let custom_client_id = match provider.as_str() {
                "google" | "gmail" | "google_calendar" | "youtube_music" => config
                    .extra
                    .get("gmailClientId")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        config
                            .extra
                            .get("googleCalendarClientId")
                            .and_then(Value::as_str)
                    }),
                "spotify" => config.extra.get("spotifyClientId").and_then(Value::as_str),
                "github" => config.extra.get("githubClientId").and_then(Value::as_str),
                "vercel" => config.extra.get("vercelClientId").and_then(Value::as_str),
                "notion" => config.extra.get("notionApiKey").and_then(Value::as_str),
                _ => None,
            };

            if let Some((auth_url, state)) =
                crate::oauth::build_auth_url(&provider, &redirect_uri, custom_client_id)
            {
                send_json_response(
                    socket,
                    "200 OK",
                    &serde_json::json!({
                        "status": "ok",
                        "auth_url": auth_url,
                        "state": state,
                        "redirect_uri": redirect_uri
                    })
                    .to_string(),
                )
                .await;
            } else {
                send_json_response(
                    socket,
                    "400 Bad Request",
                    "{\"error\":\"Invalid provider\"}",
                )
                .await;
            }
            return;
        }

        ("GET", "/api/oauth/callback") => {
            let code = query_param(query, "code").unwrap_or_default();
            let state = query_param(query, "state").unwrap_or_default();
            let provider = state.split('-').next().unwrap_or("google");
            let redirect_uri = format!("http://localhost:3000/api/oauth/callback");
            let config = tokio::task::spawn_blocking(crate::load_config)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();

            let (custom_client_id, custom_client_secret) = match provider {
                "google" | "gmail" | "google_calendar" | "youtube_music" => (
                    config
                        .extra
                        .get("gmailClientId")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            config
                                .extra
                                .get("googleCalendarClientId")
                                .and_then(Value::as_str)
                        }),
                    config
                        .extra
                        .get("gmailClientSecret")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            config
                                .extra
                                .get("googleCalendarClientSecret")
                                .and_then(Value::as_str)
                        }),
                ),
                "spotify" => (
                    config.extra.get("spotifyClientId").and_then(Value::as_str),
                    config
                        .extra
                        .get("spotifyClientSecret")
                        .and_then(Value::as_str),
                ),
                "github" => (
                    config.extra.get("githubClientId").and_then(Value::as_str),
                    config
                        .extra
                        .get("githubClientSecret")
                        .and_then(Value::as_str),
                ),
                "vercel" => (
                    config.extra.get("vercelClientId").and_then(Value::as_str),
                    config
                        .extra
                        .get("vercelClientSecret")
                        .and_then(Value::as_str),
                ),
                "notion" => (
                    config.extra.get("notionApiKey").and_then(Value::as_str),
                    None,
                ),
                _ => (None, None),
            };

            let result = crate::oauth::exchange_code(
                provider,
                &code,
                &state,
                &redirect_uri,
                custom_client_id,
                custom_client_secret,
            )
            .await;

            let html_body = match result {
                Ok(tokens) => format!(
                    "<!DOCTYPE html><html><head><title>Mint Agent Connected</title><style>body {{ font-family: system-ui, sans-serif; background: #0f172a; color: #fff; text-align: center; padding: 40px; }} .card {{ background: #1e293b; padding: 30px; border-radius: 12px; display: inline-block; box-shadow: 0 4px 20px rgba(0,0,0,0.5); }} h2 {{ color: #10b981; }}</style></head><body><div class='card'><h2>🟢 Connection Successful!</h2><p>Mint Agent has successfully connected to <strong>{}</strong> ({}).</p><p>You can close this tab now and return to Mint.</p></div><script>setTimeout(() => window.close(), 2500);</script></body></html>",
                    tokens.provider,
                    tokens.account_email.as_deref().unwrap_or("Connected")
                ),
                Err(err) => format!(
                    "<!DOCTYPE html><html><head><title>Mint OAuth Error</title><style>body {{ font-family: system-ui, sans-serif; background: #0f172a; color: #fff; text-align: center; padding: 40px; }} .card {{ background: #1e293b; padding: 30px; border-radius: 12px; display: inline-block; border: 1px solid #ef4444; }} h2 {{ color: #ef4444; }}</style></head><body><div class='card'><h2>❌ Connection Failed</h2><p>Error: {}</p></div></body></html>",
                    err
                ),
            };

            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                html_body.len(),
                html_body
            );
            let _ = socket.write_all(response.as_bytes()).await;
            return;
        }

        ("GET", "/api/oauth/status") => {
            let statuses = crate::oauth::list_oauth_statuses();
            send_json_response(
                socket,
                "200 OK",
                &serde_json::json!({ "statuses": statuses }).to_string(),
            )
            .await;
            return;
        }

        ("POST", "/api/oauth/revoke") => {
            #[derive(Deserialize)]
            struct RevokeReq {
                provider: String,
            }
            if let Ok(req) = serde_json::from_str::<RevokeReq>(body) {
                let _ = crate::oauth::revoke_oauth_tokens(&req.provider);
                send_json_response(socket, "200 OK", "{\"status\":\"ok\"}").await;
                return;
            }
            send_json_response(socket, "400 Bad Request", "{\"status\":\"error\"}").await;
            return;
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
                    if req.provider == "openai" {
                        config.openai_auth_method = "oauth".into();
                    } else if req.provider == "gemini" {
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
                        if provider == "openai" {
                            config.openai_auth_method = "oauth".into();
                        } else if provider == "gemini" {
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
                        if provider == "openai" {
                            config.openai_auth_method = "oauth".into();
                        } else if provider == "gemini" {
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

        ("POST", "/api/provider-auth/import") => {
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
            let res = tokio::task::spawn_blocking(move || {
                let mut config = crate::load_config().unwrap_or_default();
                let rec = crate::provider_auth::import_cli_credentials(&req.provider)?;
                if req.provider == "openai" {
                    config.openai_auth_method = "oauth".into();
                } else if req.provider == "gemini" {
                    config.gemini_auth_method = "oauth".into();
                }
                let _ = crate::save_config(&config);
                Ok::<_, crate::provider_auth::ProviderAuthError>((
                    rec,
                    crate::provider_auth::provider_auth_status(&config, &req.provider),
                ))
            })
            .await;
            match res {
                Ok(Ok((_rec, status))) => {
                    send_json_response(
                        socket,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "status": status }).to_string(),
                    )
                    .await;
                }
                Ok(Err(e)) => {
                    send_json_response(
                        socket,
                        "400 Bad Request",
                        &serde_json::json!({ "ok": false, "error": e.to_string() }).to_string(),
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
