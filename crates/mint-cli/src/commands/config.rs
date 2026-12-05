use anyhow::Result;
use clap::Subcommand;
use mint_core::{
    MintConfig, config_path, docker_available, initialize_config, load_config,
    sandbox_availability, set_config_value,
};

use crate::{active_model, onboard, setup, updater};

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Create the native config file and fill missing runtime defaults.
    Init,
    /// Print the config file path.
    Path,
    /// Print the config as JSON.
    Show,
    /// Set one JSON-compatible config value.
    Set { key: String, value: String },
    /// Show configured native providers and integrations.
    Doctor,
}

pub(crate) fn configured(config: &mint_core::MintConfig, keys: &[&str]) -> bool {
    keys.iter().all(|key| {
        config
            .extra
            .get(*key)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    })
}

pub fn handle_status(config: &MintConfig) -> Result<()> {
    println!("Mint native CLI");
    println!("provider: {}", config.ai_provider);
    println!("model: {}", active_model(&config.ai_provider, config));
    println!("config: {}", config_path()?.display());
    Ok(())
}

pub fn handle_config(command: ConfigCommand) -> Result<()> {
    match command {
        ConfigCommand::Init => {
            initialize_config()?;
            println!("{}", config_path()?.display());
        }
        ConfigCommand::Path => println!("{}", config_path()?.display()),
        ConfigCommand::Show => {
            println!("{}", serde_json::to_string_pretty(&load_config()?)?)
        }
        ConfigCommand::Set { key, value } => {
            let value = serde_json::from_str(&value).unwrap_or(serde_json::Value::String(value));
            println!(
                "{}",
                serde_json::to_string_pretty(&set_config_value(&key, value)?)?
            );
        }
        ConfigCommand::Doctor => {
            let config = load_config()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "configPath": config_path()?,
                    "activeProvider": config.ai_provider,
                    "availableProviders": config.available_providers(),
                    "headlessTaskQueue": config.extra["enableHeadlessTaskQueue"],
                    "sandbox": {
                        "mode": config.sandbox_mode,
                        "command": config.sandbox_command,
                        "availability": sandbox_availability(&config),
                    },
                    "dockerSandbox": {
                        "backend": config.sandbox_backend,
                        "image": config.docker_sandbox_image,
                        "available": docker_available(),
                    },
                    "updater": {
                        "enabled": config.extra["enableAutoUpdate"],
                        "endpointConfigured": configured(&config, &["updaterEndpoint"]),
                        "publicKeyConfigured": configured(&config, &["updaterPublicKey"]),
                        "automaticInstall": false,
                    },
                    "channels": {
                        "telegram": configured(&config, &["telegramBotToken"]),
                        "discord": configured(&config, &["discordBotToken"]),
                        "slack": configured(&config, &["slackBotToken", "slackAppToken"]),
                        "line": configured(&config, &["lineChannelAccessToken", "lineChannelSecret"]),
                        "whatsappCloud": configured(&config, &["whatsappCloudAccessToken", "whatsappPhoneNumberId", "whatsappVerifyToken"]),
                    },
                    "plugins": {
                        "gmail": configured(&config, &["gmailClientId", "gmailClientSecret", "gmailRefreshToken"]),
                        "googleCalendar": configured(&config, &["googleCalendarClientId", "googleCalendarClientSecret", "googleCalendarRefreshToken"]),
                        "notion": configured(&config, &["notionApiKey"]),
                    }
                }))?
            );
        }
    }
    Ok(())
}

pub fn handle_providers() -> Result<()> {
    for provider in load_config()?.available_providers() {
        println!("{provider}");
    }
    Ok(())
}

pub fn handle_update(check: bool, dry_run: bool, approve: bool) -> Result<()> {
    updater::run(check, dry_run, approve)
}

pub async fn handle_onboard() -> Result<()> {
    match onboard::run().await? {
        onboard::OnboardOutcome::SavedAndLaunch => {
            println!("\x1b[32m✔ Configuration saved. Launching Mint...\x1b[0m");
            crate::interactive::run_interactive_chat_with_session(None, false, false, None, true)
                .await?;
        }
        onboard::OnboardOutcome::SavedAndExit => {
            println!("\x1b[32m✔ Configuration saved successfully!\x1b[0m");
        }
        onboard::OnboardOutcome::Cancelled => {
            println!("\x1b[33mOnboarding cancelled.\x1b[0m");
        }
    }
    Ok(())
}

pub async fn handle_setup() -> Result<()> {
    if let Some(target) = setup::run().await? {
        crate::commands::agent::launch_mint_target(target, false).await?;
    }
    Ok(())
}

#[derive(Debug, clap::Subcommand)]
pub enum AuthCommand {
    /// Show OAuth subscription and CLI bridge status for all providers.
    Status,
    /// Sign in to a provider subscription via browser OAuth (openai, gemini).
    Login {
        provider: String,
        /// Print the authorization URL instead of opening a local browser (for SSH/headless).
        #[arg(long)]
        no_browser: bool,
    },
    /// Complete a manual/headless OAuth login using a pasted callback URL or authorization code.
    Complete {
        session_id: String,
        callback_url_or_code: String,
    },
    /// Force-refresh the stored OAuth token for a provider.
    Refresh { provider: String },
    /// Import an existing local CLI OAuth session (~/.codex/auth.json or ~/.gemini/oauth_creds.json).
    Import { provider: String },
    /// Switch a provider's auth method (api_key | oauth | cli).
    Mode { provider: String, method: String },
    /// Disconnect (and best-effort revoke) a stored Mint OAuth session for a provider.
    Logout { provider: String },
    /// Test the active authentication method for a provider.
    Test { provider: String },
}

pub async fn handle_auth(command: Option<AuthCommand>) -> Result<()> {
    let mut config = load_config()?;
    let input = match command.unwrap_or(AuthCommand::Status) {
        AuthCommand::Status => "/auth status".to_string(),
        AuthCommand::Login {
            provider,
            no_browser,
        } => {
            if no_browser {
                format!("/auth login {provider} --no-browser")
            } else {
                format!("/auth login {provider}")
            }
        }
        AuthCommand::Complete {
            session_id,
            callback_url_or_code,
        } => format!("/auth complete {session_id} {callback_url_or_code}"),
        AuthCommand::Refresh { provider } => format!("/auth refresh {provider}"),
        AuthCommand::Import { provider } => format!("/auth import {provider}"),
        AuthCommand::Mode { provider, method } => format!("/auth mode {provider} {method}"),
        AuthCommand::Logout { provider } => format!("/auth logout {provider}"),
        AuthCommand::Test { provider } => format!("/auth test {provider}"),
    };
    let req = mint_core::slash::SlashRequest {
        input,
        chat_id: None,
        cwd: None,
        surface: Some("cli".into()),
    };
    let resp = mint_core::slash::execute_async(&req, &mut config).await;
    match resp {
        mint_core::slash::SlashResponse::Message { markdown } => println!("{markdown}"),
        mint_core::slash::SlashResponse::Applied { markdown, effects } => {
            if effects
                .iter()
                .any(|e| matches!(e, mint_core::slash::SlashEffect::ConfigChanged))
            {
                mint_core::save_config(&config)?;
            }
            if !markdown.is_empty() {
                println!("{markdown}");
            }
        }
        mint_core::slash::SlashResponse::NeedsChoice { title, options, .. } => {
            println!("{title}");
            for opt in options {
                println!("  - {} ({})", opt.label, opt.value);
            }
        }
        _ => {}
    }
    Ok(())
}

pub async fn handle_usage(refresh: bool, stats: bool, days: u32) -> Result<()> {
    if stats {
        let report = mint_core::provider_usage::get_usage_analytics(days, None);
        println!(
            "{}",
            mint_core::provider_usage::format_analytics_markdown(&report)
        );
        return Ok(());
    }
    let config = load_config()?;
    let report = mint_core::provider_usage::fetch_provider_usage(&config, refresh).await;
    println!("{}", mint_core::provider_usage::format_usage_markdown(&report));
    Ok(())
}
