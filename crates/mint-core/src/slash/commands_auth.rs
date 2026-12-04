//! Shared `/auth` slash command for managing OAuth subscription & CLI-bridge
//! provider authentication across Full-Screen TUI, Desktop UI, and Web UI.

use crate::MintConfig;
use crate::provider_auth::{
    ProviderAuthMethod, disconnect_provider_oauth, import_cli_credentials,
    list_provider_auth_statuses, start_provider_oauth, test_provider_connection,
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
    let force_refresh = trimmed.eq_ignore_ascii_case("refresh")
        || trimmed.eq_ignore_ascii_case("--refresh");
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
    let arg3 = parts.next().map(|s| s.to_ascii_lowercase());

    match sub.as_str() {
        "login" => {
            let Some(p) = provider else {
                return SlashResponse::NeedsChoice {
                    command: "/auth login".into(),
                    title: "Sign in to AI subscription (OAuth)".into(),
                    options: vec![
                        SlashChoice {
                            label: "OpenAI (ChatGPT Subscription / Codex OAuth)".into(),
                            value: "openai".into(),
                        },
                        SlashChoice {
                            label: "Google (Gemini Account OAuth / CLI Import)".into(),
                            value: "gemini".into(),
                        },
                    ],
                };
            };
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
        "import" => {
            let Some(p) = provider else {
                return SlashResponse::NeedsChoice {
                    command: "/auth import".into(),
                    title: "Import existing CLI OAuth session".into(),
                    options: vec![
                        SlashChoice {
                            label: "OpenAI (~/.codex/auth.json)".into(),
                            value: "openai".into(),
                        },
                        SlashChoice {
                            label: "Google Gemini (~/.gemini/oauth_creds.json)".into(),
                            value: "gemini".into(),
                        },
                    ],
                };
            };
            match import_cli_credentials(&p) {
                Ok(rec) => {
                    set_provider_auth_method(config, &p, ProviderAuthMethod::OAuth);
                    let who = rec
                        .email
                        .as_deref()
                        .or(rec.account_id.as_deref())
                        .unwrap_or("imported session");
                    SlashResponse::Applied {
                        markdown: format!(
                            "Imported **{p}** credentials (`{who}`, source `{}`). Auth method set to `oauth`.",
                            rec.source
                        ),
                        effects: vec![SlashEffect::ConfigChanged],
                    }
                }
                Err(e) => error(e.to_string()),
            }
        }
        "mode" => {
            let Some(p) = provider else {
                return error("Usage: `/auth mode <openai|gemini|anthropic> <api_key|oauth|cli>`");
            };
            let Some(mode_raw) = arg3 else {
                let mut opts = vec![SlashChoice {
                    label: "API Key".into(),
                    value: "api_key".into(),
                }];
                if p == "openai" || p == "gemini" {
                    opts.push(SlashChoice {
                        label: "Subscription (OAuth)".into(),
                        value: "oauth".into(),
                    });
                }
                opts.push(SlashChoice {
                    label: "CLI Bridge".into(),
                    value: "cli".into(),
                });
                return SlashResponse::NeedsChoice {
                    command: format!("/auth mode {p}"),
                    title: format!("Select auth method for {p}"),
                    options: opts,
                };
            };
            let method = ProviderAuthMethod::parse(&mode_raw);
            if !set_provider_auth_method(config, &p, method) {
                return error(format!(
                    "Unsupported provider `{p}`. Supported: `openai`, `gemini`, `anthropic`."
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
                return error("Usage: `/auth logout <openai|gemini>`");
            };
            match disconnect_provider_oauth(&p) {
                Ok(removed) => {
                    let mut effects = Vec::new();
                    if p == "openai" && config.openai_auth_method == "oauth" {
                        config.openai_auth_method = "api_key".into();
                        effects.push(SlashEffect::ConfigChanged);
                    } else if p == "gemini" && config.gemini_auth_method == "oauth" {
                        config.gemini_auth_method = "api_key".into();
                        effects.push(SlashEffect::ConfigChanged);
                    }
                    let msg = if removed {
                        format!("Disconnected stored OAuth session for **{p}**.")
                    } else {
                        format!("No Mint-stored OAuth session found for **{p}**.")
                    };
                    if effects.is_empty() {
                        message(msg)
                    } else {
                        SlashResponse::Applied {
                            markdown: msg,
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
            "Usage: `/auth [status | login <openai|gemini> | import <openai|gemini> | mode <provider> <api_key|oauth|cli> | logout <provider> | test [provider]]`",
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
        _ => false,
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
        let ready_badge = if s.ready { "✅ Ready" } else { "⚠️ Not ready" };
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
            "| **{}** | `{}` | {} — {} | {} |",
            s.provider, s.auth_method, ready_badge, s.summary, cli_info
        ));
    }
    lines.push(String::new());
    lines.push(
        "Commands: `/auth login openai` · `/auth login gemini` · `/auth import <openai|gemini>` · `/auth mode <provider> <api_key|oauth|cli>` · `/auth test <provider>`".to_string(),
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
                Box::new(|c: &MintConfig| c.openai_auth_method == "cli") as Box<dyn Fn(&MintConfig) -> bool>,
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
                    assert!(effects.iter().any(|e| matches!(e, SlashEffect::ConfigChanged)));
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
                assert_eq!(values, vec!["api_key", "oauth", "cli"]);
            }
            _ => panic!("expected NeedsChoice for `/auth mode openai`"),
        }
    }
}
