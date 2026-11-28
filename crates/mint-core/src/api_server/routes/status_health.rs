use super::RequestCtx;
use tokio::net::TcpStream;

use super::super::*;

pub(in crate::api_server) async fn execute(ctx: RequestCtx<'_>, socket: TcpStream) {
    let RequestCtx {
        method,
        route,
        query: _query,
        body: _body,
        request_str: _request_str,
        request_bytes: _request_bytes,
        header_end: _header_end,
        auth_label: _auth_label,
    } = ctx;
    match (method, route) {
        ("GET", "/api/status") => {
            let config = load_config().unwrap_or_default();
            let path_str = config_path()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let active = config.ai_provider.clone();
            let available: Vec<String> = config
                .available_providers()
                .into_iter()
                .map(|s| s.to_string())
                .collect();
            let status_json = serde_json::json!({
                "backend": "rust-api-server",
                "version": env!("CARGO_PKG_VERSION"),
                "configPath": path_str,
                "activeProvider": active,
                "availableProviders": available,
                "integrations": {},
                "localIp": get_local_ip()
            });
            send_json_response(socket, "200 OK", &status_json.to_string()).await;
        }

        ("GET", "/api/discover-environment") => {
            let config = load_config().unwrap_or_default();
            let discovery =
                tokio::task::spawn_blocking(move || crate::discover_environment(&config))
                    .await
                    .unwrap_or_else(|_| crate::EnvironmentDiscovery {
                        has_configured_provider: false,
                        detected: Vec::new(),
                    });
            let json = serde_json::to_string(&discovery).unwrap_or_else(|_| "{}".to_owned());
            send_json_response(socket, "200 OK", &json).await;
        }

        ("POST", "/api/bridges/test") => {
            let parsed: Value = serde_json::from_str(_body).unwrap_or(Value::Null);
            let channel = parsed["channel"].as_str().unwrap_or_default();
            let config = load_config().unwrap_or_default();
            let body =
                match crate::integrations::remote_session::test_bridge_connection(channel, &config)
                    .await
                {
                    Ok(detail) => serde_json::json!({ "ok": true, "detail": detail }),
                    Err(error) => serde_json::json!({ "ok": false, "detail": error }),
                };
            send_json_response(socket, "200 OK", &body.to_string()).await;
        }

        ("GET", "/api/gateway/health") => {
            // Unauthenticated like `/api/status` above — this is operational
            // status (which bridges are alive), not user data, and it's the
            // whole point of the endpoint: check it remotely (over an SSH
            // tunnel/Tailscale) without needing a login round-trip first.
            let config = load_config().unwrap_or_default();
            let bridges = [
                ("enableTelegramBridge", "telegram"),
                ("enableDiscordBridge", "discord"),
                ("enableSlackBridge", "slack"),
                ("enableLineBridge", "line"),
                ("enableWhatsappBridge", "whatsapp"),
                ("enableSignalBridge", "signal"),
                ("enableEmailBridge", "email"),
            ];
            let snapshot = crate::bridge_health::snapshot();
            let items: Vec<Value> = bridges
                .iter()
                .map(|&(enabled_key, name)| {
                    let enabled = config
                        .extra
                        .get(enabled_key)
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let health = snapshot.iter().find(|entry| entry.name == name);
                    json!({
                        "name": name,
                        "enabled": enabled,
                        "startedAt": health.and_then(|h| h.started_at),
                        "lastSuccessAt": health.and_then(|h| h.last_success_at),
                        "lastErrorAt": health.and_then(|h| h.last_error_at),
                        "lastError": health.and_then(|h| h.last_error.clone()),
                        "consecutiveFailures": health.map(|h| h.consecutive_failures).unwrap_or(0),
                    })
                })
                .collect();
            send_json_response(socket, "200 OK", &json!({ "bridges": items }).to_string()).await;
        }

        ("GET", "/api/detect-tools") => {
            let tools_json = tokio::task::spawn_blocking(|| {
                serde_json::json!({
                    "docker": crate::config::which("docker"),
                    "git": crate::config::which("git"),
                    "gh": crate::config::which("gh"),
                    "node": crate::config::which("node")
                })
            })
            .await
            .unwrap_or_else(|_| serde_json::json!({ "docker": false, "git": false, "gh": false, "node": false }));
            send_json_response(socket, "200 OK", &tools_json.to_string()).await;
        }

        ("GET", "/api/system-info") => {
            let info = tokio::task::spawn_blocking(system_info)
                .await
                .unwrap_or_default();
            send_json_response(socket, "200 OK", &info.to_string()).await;
        }

        ("GET", "/api/smart-context") => {
            let context = tokio::task::spawn_blocking(smart_context)
                .await
                .unwrap_or_default();
            send_json_response(socket, "200 OK", &context.to_string()).await;
        }

        _ => unreachable!(
            "api_server routed an unhandled route into routes::status_health::execute: {method} {route}"
        ),
    }
}
