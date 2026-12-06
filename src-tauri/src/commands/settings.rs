use crate::native::actions::integration_status;
use crate::native::updater::{
    AvailableUpdate, UpdateChannelStatus, check as check_update, install as install_update,
    status as updater_status,
};
use crate::native::windows::{close_window, open_desktop_window, position_widget};
use mint_core::{MintConfig, classify_shell_command, config_path, load_config, save_config};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RuntimeStatus {
    backend: &'static str,
    config_path: String,
    active_provider: String,
    active_model: String,
    available_providers: Vec<String>,
    integrations: Value,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedTools {
    pub docker: bool,
    pub git: bool,
    pub gh: bool,
    pub node: bool,
}

#[tauri::command]
pub(crate) fn get_runtime_status() -> Result<RuntimeStatus, String> {
    let config = load_config().map_err(|error| error.to_string())?;
    Ok(RuntimeStatus {
        backend: "rust",
        config_path: config_path()
            .map_err(|error| error.to_string())?
            .display()
            .to_string(),
        active_provider: config.ai_provider.clone(),
        active_model: config.active_model().to_string(),
        available_providers: config.available_providers(),
        integrations: integration_status(&config),
    })
}

#[tauri::command]
pub(crate) fn get_config() -> Result<MintConfig, String> {
    load_config().map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn discover_environment() -> Result<mint_core::EnvironmentDiscovery, String> {
    let config = load_config().map_err(|error| error.to_string())?;
    tokio::task::spawn_blocking(move || mint_core::discover_environment(&config))
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn test_bridge_connection(channel: String) -> Result<serde_json::Value, String> {
    let config = load_config().map_err(|error| error.to_string())?;
    match mint_core::integrations::remote_session::test_bridge_connection(&channel, &config).await {
        Ok(detail) => Ok(serde_json::json!({ "ok": true, "detail": detail })),
        Err(error) => Ok(serde_json::json!({ "ok": false, "detail": error })),
    }
}

#[tauri::command]
pub(crate) async fn get_provider_auth_status()
-> Result<Vec<mint_core::provider_auth::ProviderAuthStatus>, String> {
    let config = load_config().map_err(|error| error.to_string())?;
    tokio::task::spawn_blocking(move || {
        mint_core::provider_auth::list_provider_auth_statuses(&config)
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn start_provider_oauth(
    app: AppHandle,
    provider: String,
) -> Result<mint_core::provider_auth::ProviderAuthStatus, String> {
    let mut config = load_config().map_err(|error| error.to_string())?;
    mint_core::provider_auth::start_provider_oauth(&config, &provider)
        .await
        .map_err(|error| error.to_string())?;
    if provider == "openai" {
        config.openai_auth_method = "oauth".into();
    } else if provider == "gemini" {
        config.gemini_auth_method = "oauth".into();
    }
    save_config(&config).map_err(|error| error.to_string())?;
    let _ = app.emit("settings-changed", &config);
    Ok(mint_core::provider_auth::provider_auth_status(
        &config, &provider,
    ))
}

#[tauri::command]
pub(crate) async fn import_provider_cli_auth(
    app: AppHandle,
    provider: String,
) -> Result<mint_core::provider_auth::ProviderAuthStatus, String> {
    let mut config = load_config().map_err(|error| error.to_string())?;
    mint_core::provider_auth::import_cli_credentials(&provider)
        .map_err(|error| error.to_string())?;
    if provider == "openai" {
        config.openai_auth_method = "oauth".into();
    } else if provider == "gemini" {
        config.gemini_auth_method = "oauth".into();
    }
    save_config(&config).map_err(|error| error.to_string())?;
    let _ = app.emit("settings-changed", &config);
    Ok(mint_core::provider_auth::provider_auth_status(
        &config, &provider,
    ))
}

#[tauri::command]
pub(crate) async fn begin_provider_oauth(
    provider: String,
    open_browser: Option<bool>,
) -> Result<mint_core::provider_auth::OAuthSessionStart, String> {
    let config = load_config().map_err(|error| error.to_string())?;
    mint_core::provider_auth::begin_provider_oauth_session(
        &config,
        &provider,
        open_browser.unwrap_or(true),
    )
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn poll_provider_oauth(
    app: AppHandle,
    session_id: String,
) -> Result<serde_json::Value, String> {
    match mint_core::provider_auth::poll_provider_oauth_session(&session_id).await {
        mint_core::provider_auth::OAuthSessionPollResult::Pending { expires_at } => {
            Ok(serde_json::json!({ "state": "pending", "expiresAt": expires_at }))
        }
        mint_core::provider_auth::OAuthSessionPollResult::Completed { record } => {
            let mut config = load_config().map_err(|error| error.to_string())?;
            if record.provider == "openai" {
                config.openai_auth_method = "oauth".into();
            } else if record.provider == "gemini" {
                config.gemini_auth_method = "oauth".into();
            }
            save_config(&config).map_err(|error| error.to_string())?;
            let _ = app.emit("settings-changed", &config);
            let status = mint_core::provider_auth::provider_auth_status(&config, &record.provider);
            Ok(serde_json::json!({ "state": "completed", "status": status }))
        }
        mint_core::provider_auth::OAuthSessionPollResult::Failed { error } => {
            Ok(serde_json::json!({ "state": "failed", "error": error }))
        }
        mint_core::provider_auth::OAuthSessionPollResult::NotFound => {
            Ok(serde_json::json!({ "state": "not_found" }))
        }
    }
}

#[tauri::command]
pub(crate) async fn complete_provider_oauth_manual(
    app: AppHandle,
    session_id: String,
    callback_input: String,
) -> Result<mint_core::provider_auth::ProviderAuthStatus, String> {
    let record =
        mint_core::provider_auth::complete_provider_oauth_manual(&session_id, &callback_input)
            .await
            .map_err(|error| error.to_string())?;
    let mut config = load_config().map_err(|error| error.to_string())?;
    if record.provider == "openai" {
        config.openai_auth_method = "oauth".into();
    } else if record.provider == "gemini" {
        config.gemini_auth_method = "oauth".into();
    }
    save_config(&config).map_err(|error| error.to_string())?;
    let _ = app.emit("settings-changed", &config);
    Ok(mint_core::provider_auth::provider_auth_status(
        &config,
        &record.provider,
    ))
}

#[tauri::command]
pub(crate) async fn refresh_provider_oauth(
    provider: String,
) -> Result<mint_core::provider_auth::ProviderAuthStatus, String> {
    let client = mint_core::HTTP_CLIENT.clone();
    mint_core::provider_auth::refresh_provider_oauth_now(&client, &provider)
        .await
        .map_err(|error| error.to_string())?;
    let config = load_config().map_err(|error| error.to_string())?;
    Ok(mint_core::provider_auth::provider_auth_status(
        &config, &provider,
    ))
}

#[tauri::command]
pub(crate) async fn disconnect_provider_oauth(
    app: AppHandle,
    provider: String,
) -> Result<mint_core::provider_auth::ProviderDisconnectResult, String> {
    let client = mint_core::HTTP_CLIENT.clone();
    let result = mint_core::provider_auth::disconnect_and_revoke_provider_oauth(&client, &provider)
        .await
        .map_err(|error| error.to_string())?;
    if let Ok(mut config) = load_config() {
        if provider == "openai" && config.openai_auth_method == "oauth" {
            config.openai_auth_method = "api_key".into();
            let _ = save_config(&config);
            let _ = app.emit("settings-changed", &config);
        } else if provider == "gemini" && config.gemini_auth_method == "oauth" {
            config.gemini_auth_method = "api_key".into();
            let _ = save_config(&config);
            let _ = app.emit("settings-changed", &config);
        }
    }
    Ok(result)
}

#[tauri::command]
pub(crate) async fn get_provider_usage(
    force_refresh: Option<bool>,
) -> Result<mint_core::provider_usage::ProviderUsageReport, String> {
    let config = load_config().map_err(|error| error.to_string())?;
    Ok(
        mint_core::provider_usage::fetch_provider_usage(&config, force_refresh.unwrap_or(false))
            .await,
    )
}

#[tauri::command]
pub(crate) async fn get_usage_analytics(
    days: Option<u32>,
    provider: Option<String>,
) -> Result<mint_core::memory::UsageAnalyticsReport, String> {
    let d = days.unwrap_or(30);
    tokio::task::spawn_blocking(move || {
        mint_core::provider_usage::get_usage_analytics(d, provider.as_deref())
    })
    .await
    .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) async fn test_provider_connection(
    provider: String,
    auth_method: Option<String>,
) -> Result<mint_core::provider_auth::ProviderConnectionTestResult, String> {
    let config = load_config().map_err(|error| error.to_string())?;
    Ok(mint_core::provider_auth::test_provider_connection(
        &config,
        &provider,
        auth_method.as_deref(),
    )
    .await)
}

#[tauri::command]
pub(crate) fn get_updater_status() -> Result<UpdateChannelStatus, String> {
    Ok(updater_status(
        &load_config().map_err(|error| error.to_string())?,
    ))
}

#[tauri::command]
pub(crate) async fn check_for_updates(app: AppHandle) -> Result<AvailableUpdate, String> {
    check_update(&app, &load_config().map_err(|error| error.to_string())?).await
}

#[tauri::command]
pub(crate) async fn install_available_update(
    app: AppHandle,
    approved: bool,
) -> Result<String, String> {
    install_update(
        &app,
        &load_config().map_err(|error| error.to_string())?,
        approved,
    )
    .await
}

#[tauri::command]
pub(crate) fn update_config(app: AppHandle, config: MintConfig) -> Result<(), String> {
    save_config(&config).map_err(|error| error.to_string())?;
    let _ = app.emit("settings-changed", &config);
    if config.show_desktop_widget {
        let _ = open_desktop_window(&app, "widget");
        position_widget(&app);
    } else if app.get_webview_window("widget").is_some() {
        let _ = close_window(&app, "widget");
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn set_active_model(
    app: AppHandle,
    provider: String,
    model: Option<String>,
) -> Result<String, String> {
    let mut config = load_config().map_err(|error| error.to_string())?;
    let display_name = config
        .set_active_model(&provider, model.as_deref())
        .map_err(|error| error.to_string())?;
    let _ = app.emit("settings-changed", &config);
    Ok(display_name)
}

#[tauri::command]
pub(crate) fn inspect_shell_command(command: String) -> mint_core::ShellClassification {
    classify_shell_command(&command)
}

#[tauri::command]
pub(crate) async fn detect_system_tools() -> Result<DetectedTools, String> {
    Ok(DetectedTools {
        docker: mint_core::config::which("docker"),
        git: mint_core::config::which("git"),
        gh: mint_core::config::which("gh"),
        node: mint_core::config::which("node"),
    })
}

/// Fetch the live model list for `provider` from its API.
///
/// Returns the provider list with the same preset fallback policy
/// used by the CLI picker. The UI form can supply an API key not yet saved to
/// config.
#[tauri::command]
pub(crate) async fn fetch_provider_models(
    provider: String,
    api_key: String,
    base_url: Option<String>,
    auth_method: Option<String>,
) -> Result<Vec<String>, String> {
    let config = load_config().map_err(|e| e.to_string())?;
    Ok(
        mint_core::slash::models::model_options_for_provider_with_auth_async(
            &config,
            &provider,
            &api_key,
            base_url.as_deref(),
            auth_method.as_deref(),
        )
        .await,
    )
}
