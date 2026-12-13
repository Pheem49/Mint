//! Shared `/auth` slash command for managing OAuth subscription & CLI-bridge
//! provider authentication across Full-Screen TUI, Desktop UI, and Web UI.

use crate::MintConfig;
use crate::provider_auth::{
    ProviderAuthMethod, begin_provider_oauth_session, complete_provider_oauth_manual,
    disconnect_and_revoke_provider_oauth, list_provider_auth_statuses, refresh_provider_oauth_now,
    start_provider_oauth, test_provider_connection,
};
use crate::provider_usage::{
    fetch_provider_usage, format_analytics_markdown, format_usage_markdown, get_usage_analytics,
};

use super::{SlashChoice, SlashEffect, SlashResponse, error, message};

pub(super) async fn cmd_usage_async(rest: &str, config: &MintConfig) -> SlashResponse {
    let trimmed = rest.trim();
    if trimmed.to_ascii_lowercase().starts_with("stats") {
        let arg = trimmed
            .split_whitespace()
            .nth(1)
            .unwrap_or("30d")
            .to_ascii_lowercase();
        let days = match arg.as_str() {
            "7" | "7d" => 7,
            "90" | "90d" => 90,
            "all" | "0" => 0,
            _ => 30,
        };
        let report = tokio::task::spawn_blocking(move || get_usage_analytics(days, None))
            .await
            .unwrap_or_else(|_| get_usage_analytics(days, None));
        return message(format_analytics_markdown(&report));
    }
    let force_refresh =
        trimmed.eq_ignore_ascii_case("refresh") || trimmed.eq_ignore_ascii_case("--refresh");
    let report = fetch_provider_usage(config, force_refresh).await;
    message(format_usage_markdown(&report))
}

pub(super) async fn cmd_auth_async(rest: &str, config: &mut MintConfig) -> SlashResponse {
    let trimmed = rest.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("status") {
        return render_auth_status(config);
    }

    let mut parts = trimmed.split_whitespace();
    let sub = parts.next().unwrap_or("").to_ascii_lowercase();
    let provider = parts.next().map(|s| s.to_ascii_lowercase());
    let rest_after_arg2: String = parts.collect::<Vec<_>>().join(" ");
    let arg3 = rest_after_arg2
        .split_whitespace()
        .next()
        .map(|s| s.to_ascii_lowercase());

    match sub.as_str() {
        "login" => {
            let Some(p) = provider else {
                return SlashResponse::NeedsChoice {
                    command: "/auth login".into(),
                    title: "Sign in via OAuth".into(),
                    options: vec![SlashChoice {
                        label: "Google (Gemini Account OAuth — BYO Client ID)".into(),
                        value: "gemini".into(),
                    }],
                };
            };
            if p == "openai" {
                return error(
                    "OpenAI ChatGPT Subscription OAuth has been removed to comply with OpenAI Terms of Service. Use an OpenAI API Key (`/auth mode openai api_key`) or the official Codex CLI Bridge (`/auth mode openai cli`).",
                );
            }
            let manual_flag = rest_after_arg2.split_whitespace().any(|f| {
                f.eq_ignore_ascii_case("--manual") || f.eq_ignore_ascii_case("--no-browser")
            });
            let is_ssh = std::env::var_os("SSH_CONNECTION").is_some()
                || std::env::var_os("SSH_TTY").is_some();

            if manual_flag || is_ssh {
                match begin_provider_oauth_session(config, &p, false).await {
                    Ok(session) => {
                        return message(format!(
                            "### Manual / Remote OAuth Sign-in (`{p}`)\n\n\
                             1. Open this URL in any browser:\n\
                                `{}`\n\
                             2. After signing in, copy the full redirected callback URL (or `code` value) and run:\n\
                                `/auth complete {} \"<pasted_callback_url_or_code>\"`\n\n\
                             _Session ID: `{}` · Loopback listener active: `{}`_",
                            session.authorize_url,
                            session.session_id,
                            session.session_id,
                            session.loopback_active
                        ));
                    }
                    Err(e) => return error(format!("Failed to start manual OAuth for `{p}`: {e}")),
                }
            }

            match start_provider_oauth(config, &p).await {
                Ok(rec) => {
                    set_provider_auth_method(config, &p, ProviderAuthMethod::OAuth);
                    let who = rec
                        .email
                        .as_deref()
                        .or(rec.account_id.as_deref())
                        .unwrap_or("active session");
                    SlashResponse::Applied {
                        markdown: format!(
                            "Signed in to **{p}** subscription (`{who}`, via `{}`). Auth method set to `oauth`.",
                            rec.source
                        ),
                        effects: vec![SlashEffect::ConfigChanged],
                    }
                }
                Err(e) => error(format!("OAuth sign-in failed for `{p}`: {e}")),
            }
        }
        "complete" => {
            let Some(session_id) = provider else {
                return error("Usage: `/auth complete <session_id> <callback_url_or_code>`");
            };
            if rest_after_arg2.trim().is_empty() {
                return error("Usage: `/auth complete <session_id> <callback_url_or_code>`");
            }
            match complete_provider_oauth_manual(&session_id, &rest_after_arg2).await {
                Ok(rec) => {
                    set_provider_auth_method(config, &rec.provider, ProviderAuthMethod::OAuth);
                    let who = rec
                        .email
                        .as_deref()
                        .or(rec.account_id.as_deref())
                        .unwrap_or("active session");
                    SlashResponse::Applied {
                        markdown: format!(
                            "Completed OAuth sign-in for **{}** (`{who}`, via `{}`). Auth method set to `oauth`.",
                            rec.provider, rec.source
                        ),
                        effects: vec![SlashEffect::ConfigChanged],
                    }
                }
                Err(e) => error(format!("Failed to complete OAuth session: {e}")),
            }
        }
        "refresh" => {
            let target = provider.unwrap_or_else(|| config.ai_provider.clone());
            let client = crate::HTTP_CLIENT.clone();
            match refresh_provider_oauth_now(&client, &target).await {
                Ok(rec) => {
                    let who = rec
                        .email
                        .as_deref()
                        .or(rec.account_id.as_deref())
                        .unwrap_or("active session");
                    let exp_note = rec
                        .expires_at
                        .map(|e| format!(" · {}", format_expiry_badge(e)))
                        .unwrap_or_default();
                    message(format!(
                        "✅ Refreshed OAuth token for **{target}** (`{who}`{exp_note})."
                    ))
                }
                Err(e) => error(format!("Failed to refresh OAuth token for `{target}`: {e}")),
            }
        }
        "import" => error(
            "Importing external CLI OAuth credentials (`~/.codex/auth.json`, `~/.gemini/oauth_creds.json`, `~/.claude/`) is disabled to comply with provider Terms of Service. Use an API Key, official CLI Bridge (`codex`/`agy`/`gemini`/`claude`), or your own Google Cloud OAuth Client ID (`GEMINI_OAUTH_CLIENT_ID`).",
        ),
        "mode" => {
            let Some(p) = provider else {
                return error(
                    "Usage: `/auth mode <openai|gemini|anthropic|opencode> <api_key|oauth|cli>`",
                );
            };
            let Some(mode_raw) = arg3 else {
                let mut opts = vec![SlashChoice {
                    label: if p == "opencode" {
                        "API Key (OpenCode Zen)".into()
                    } else {
                        "API Key".into()
                    },
                    value: "api_key".into(),
                }];
                if p == "gemini" {
                    opts.push(SlashChoice {
                        label: "Google Account (OAuth)".into(),
                        value: "oauth".into(),
                    });
                }
                opts.push(SlashChoice {
                    label: if p == "opencode" {
                        "CLI Bridge (opencode)".into()
                    } else {
                        "CLI Bridge".into()
                    },
                    value: "cli".into(),
                });
                return SlashResponse::NeedsChoice {
                    command: format!("/auth mode {p}"),
                    title: format!("Select auth method for {p}"),
                    options: opts,
                };
            };
            let method = ProviderAuthMethod::parse(&mode_raw);
            if method == ProviderAuthMethod::OAuth && p != "gemini" {
                return error(format!(
                    "OAuth mode is not supported for `{p}` (removed/disabled for Terms of Service compliance). Use `api_key` or `cli` instead."
                ));
            }
            if !set_provider_auth_method(config, &p, method) {
                return error(format!(
                    "Unsupported provider `{p}`. Supported: `openai`, `gemini`, `anthropic`, `opencode`."
                ));
            }
            SlashResponse::Applied {
                markdown: format!(
                    "Set **{p}** authentication method to `{}`.",
                    method.as_str()
                ),
                effects: vec![SlashEffect::ConfigChanged],
            }
        }
        "logout" => {
            let Some(p) = provider else {
                return error("Usage: `/auth logout <gemini>`");
            };
            let client = crate::HTTP_CLIENT.clone();
            match disconnect_and_revoke_provider_oauth(&client, &p).await {
                Ok(res) => {
                    let mut effects = Vec::new();
                    if p == "openai" && config.openai_auth_method == "oauth" {
                        config.openai_auth_method = "api_key".into();
                        effects.push(SlashEffect::ConfigChanged);
                    } else if p == "gemini" && config.gemini_auth_method == "oauth" {
                        config.gemini_auth_method = "api_key".into();
                        effects.push(SlashEffect::ConfigChanged);
                    }
                    if effects.is_empty() {
                        message(res.detail)
                    } else {
                        SlashResponse::Applied {
                            markdown: res.detail,
                            effects,
                        }
                    }
                }
                Err(e) => error(format!("Failed to disconnect `{p}`: {e}")),
            }
        }
        "test" => {
            let target = provider.unwrap_or_else(|| config.ai_provider.clone());
            let res = test_provider_connection(config, &target, arg3.as_deref()).await;
            let icon = if res.ok { "✅" } else { "❌" };
            message(format!(
                "{icon} **{}** (`{}`): {}",
                res.provider, res.auth_method, res.detail
            ))
        }
        _ => error(
            "Usage: `/auth [status | login gemini [--no-browser] | complete <session_id> <url_or_code> | refresh <provider> | mode <provider> <api_key|oauth|cli> | logout <provider> | test [provider]]`",
        ),
    }
}

fn set_provider_auth_method(
    config: &mut MintConfig,
    provider: &str,
    method: ProviderAuthMethod,
) -> bool {
    match provider {
        "openai" => {
            config.openai_auth_method = method.as_str().to_string();
            true
        }
        "gemini" => {
            config.gemini_auth_method = method.as_str().to_string();
            true
        }
        "anthropic" => {
            config.anthropic_auth_method = method.as_str().to_string();
            true
        }
        "opencode" => {
            if matches!(method, ProviderAuthMethod::ApiKey | ProviderAuthMethod::Cli) {
                config.opencode_auth_method = method.as_str().to_string();
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

fn format_expiry_badge(expires_at: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let diff = expires_at - now;
    if diff <= 0 {
        "expired".to_string()
    } else if diff < 3600 {
        format!("expires in {}m", (diff / 60).max(1))
    } else if diff < 86400 {
        format!("expires in {}h", diff / 3600)
    } else {
        format!("expires in {}d", diff / 86400)
    }
}

fn render_auth_status(config: &MintConfig) -> SlashResponse {
    let statuses = list_provider_auth_statuses(config);
    let mut lines = vec![
        "### Provider Authentication Status".to_string(),
        String::new(),
        "| Provider | Auth Method | Status | CLI Binary |".to_string(),
        "| --- | --- | --- | --- |".to_string(),
    ];
    for s in statuses {
        let ready_badge = if s.ready {
            "✅ Ready"
        } else {
            "⚠️ Not ready"
        };
        let expiry_suffix = s
            .expires_at
            .map(|e| format!(" · {}", format_expiry_badge(e)))
            .unwrap_or_default();
        let cli_info = if s.cli.installed {
            format!(
                "`{}`{}",
                s.cli.binary,
                s.cli
                    .version
                    .as_deref()
                    .map(|v| format!(" ({v})"))
                    .unwrap_or_default()
            )
        } else {
            format!("`{}` not found", s.cli.binary)
        };
        lines.push(format!(
            "| **{}** | `{}` | {} — {}{} | {} |",
            s.provider, s.auth_method, ready_badge, s.summary, expiry_suffix, cli_info
        ));
    }
    lines.push(String::new());
    lines.push(
        "Commands: `/auth login gemini [--no-browser]` · `/auth complete <session_id> <url_or_code>` · `/auth refresh <provider>` · `/auth mode <provider> <api_key|oauth|cli>` · `/auth logout <provider>` · `/auth test <provider>`".to_string(),
    );
    message(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slash::{SlashRequest, execute_async};

    #[tokio::test]
    async fn auth_status_renders_provider_table() {
        let mut config = MintConfig::default();
        let req = SlashRequest {
            input: "/auth status".into(),
            chat_id: None,
            cwd: None,
            surface: Some("cli".into()),
        };
        let resp = execute_async(&req, &mut config).await;
        match resp {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Provider Authentication Status"));
                assert!(markdown.contains("**openai**"));
                assert!(markdown.contains("**gemini**"));
            }
            _ => panic!("expected Message for /auth status"),
        }
    }

    #[tokio::test]
    async fn auth_mode_updates_config_and_emits_config_changed() {
        let mut config = MintConfig::default();
        for (cmd, check) in [
            (
                "/auth mode openai cli",
                Box::new(|c: &MintConfig| c.openai_auth_method == "cli")
                    as Box<dyn Fn(&MintConfig) -> bool>,
            ),
            (
                "/auth mode gemini oauth",
                Box::new(|c: &MintConfig| c.gemini_auth_method == "oauth"),
            ),
            (
                "/auth mode anthropic cli",
                Box::new(|c: &MintConfig| c.anthropic_auth_method == "cli"),
            ),
        ] {
            let req = SlashRequest {
                input: cmd.into(),
                chat_id: None,
                cwd: None,
                surface: Some("desktop".into()),
            };
            let resp = execute_async(&req, &mut config).await;
            match resp {
                SlashResponse::Applied { effects, .. } => {
                    assert!(
                        effects
                            .iter()
                            .any(|e| matches!(e, SlashEffect::ConfigChanged))
                    );
                    assert!(check(&config), "config check failed for `{cmd}`");
                }
                _ => panic!("expected Applied for `{cmd}`"),
            }
        }
    }

    #[tokio::test]
    async fn auth_mode_without_method_returns_choice_picker() {
        let mut config = MintConfig::default();
        let req = SlashRequest {
            input: "/auth mode openai".into(),
            chat_id: None,
            cwd: None,
            surface: Some("web".into()),
        };
        let resp = execute_async(&req, &mut config).await;
        match resp {
            SlashResponse::NeedsChoice { options, .. } => {
                let values: Vec<&str> = options.iter().map(|o| o.value.as_str()).collect();
                assert_eq!(values, vec!["api_key", "cli"]);
            }
            _ => panic!("expected NeedsChoice for `/auth mode openai`"),
        }

        let reject_req = SlashRequest {
            input: "/auth mode openai oauth".into(),
            chat_id: None,
            cwd: None,
            surface: Some("web".into()),
        };
        let reject_resp = execute_async(&reject_req, &mut config).await;
        match reject_resp {
            SlashResponse::Message { markdown } => {
                assert!(
                    markdown.contains("not supported") || markdown.contains("Terms of Service"),
                    "unexpected message: {markdown}"
                );
            }
            _ => panic!("expected Message error for `/auth mode openai oauth`"),
        }
        assert_eq!(config.openai_auth_method, "api_key");
    }

    #[tokio::test]
    async fn auth_mode_opencode_supports_api_key_and_cli_and_rejects_oauth() {
        let mut config = MintConfig::default();

        let picker_req = SlashRequest {
            input: "/auth mode opencode".into(),
            chat_id: None,
            cwd: None,
            surface: Some("cli".into()),
        };
        match execute_async(&picker_req, &mut config).await {
            SlashResponse::NeedsChoice { options, .. } => {
                let values: Vec<&str> = options.iter().map(|o| o.value.as_str()).collect();
                assert_eq!(values, vec!["api_key", "cli"]);
            }
            _ => panic!("expected NeedsChoice for `/auth mode opencode`"),
        }

        let api_key_req = SlashRequest {
            input: "/auth mode opencode api_key".into(),
            chat_id: None,
            cwd: None,
            surface: Some("cli".into()),
        };
        assert!(matches!(
            execute_async(&api_key_req, &mut config).await,
            SlashResponse::Applied { .. }
        ));
        assert_eq!(config.opencode_auth_method, "api_key");

        let cli_req = SlashRequest {
            input: "/auth mode opencode cli".into(),
            chat_id: None,
            cwd: None,
            surface: Some("cli".into()),
        };
        assert!(matches!(
            execute_async(&cli_req, &mut config).await,
            SlashResponse::Applied { .. }
        ));
        assert_eq!(config.opencode_auth_method, "cli");

        let oauth_req = SlashRequest {
            input: "/auth mode opencode oauth".into(),
            chat_id: None,
            cwd: None,
            surface: Some("cli".into()),
        };
        match execute_async(&oauth_req, &mut config).await {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("OAuth mode is not supported"));
            }
            _ => panic!("expected error message for `/auth mode opencode oauth`"),
        }
    }
}
