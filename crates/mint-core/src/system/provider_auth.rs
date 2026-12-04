//! Provider-level OAuth subscription & CLI-bridge credential manager.
//!
//! Deep module sitting behind a small interface so `agent/chat`, `/auth`,
//! Tauri Desktop IPC, and the Web API server share one authoritative source
//! of truth for provider authentication state, token storage, token refresh,
//! PKCE loopback login, and local CLI detection.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use uuid::Uuid;

use crate::MintConfig;

/// OpenAI Codex CLI public OAuth client ID (PKCE, no client secret).
const OPENAI_CODEX_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const OPENAI_OAUTH_AUTH_URL: &str = "https://auth.openai.com/oauth/authorize";
const OPENAI_OAUTH_TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const OPENAI_OAUTH_CALLBACK_PORT: u16 = 1455;
const OPENAI_OAUTH_REDIRECT_URI: &str = "http://localhost:1455/auth/callback";

const GOOGLE_OAUTH_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

#[derive(Debug, Error)]
pub enum ProviderAuthError {
    #[error("unsupported provider '{0}' for subscription/CLI authentication")]
    UnsupportedProvider(String),
    #[error("unable to determine Mint config directory")]
    ConfigDirUnavailable,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("OAuth login failed: {0}")]
    OAuthFailed(String),
    #[error("OAuth login timed out waiting for browser callback")]
    OAuthTimedOut,
    #[error("no credentials found for provider '{0}': {1}")]
    NotConnected(String, String),
}

/// How Mint Agent authenticates requests to a given AI provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderAuthMethod {
    #[default]
    ApiKey,
    OAuth,
    Cli,
}

impl ProviderAuthMethod {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "oauth" | "subscription" | "chatgpt" | "google" => Self::OAuth,
            "cli" | "cli_bridge" | "codex" | "gemini_cli" | "claude_code" => Self::Cli,
            _ => Self::ApiKey,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::OAuth => "oauth",
            Self::Cli => "cli",
        }
    }
}

/// Persisted OAuth / subscription session token for a single provider.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderTokenRecord {
    pub provider: String,
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Unix timestamp in seconds when `access_token` expires, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Where this credential came from: `"mint_oauth"`, `"codex_cli"`, `"gemini_cli"`.
    #[serde(default = "default_source")]
    pub source: String,
    /// Optional OAuth client ID used to mint/refresh this token (for Google custom client IDs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
}

fn default_source() -> String {
    "mint_oauth".to_string()
}

impl ProviderTokenRecord {
    /// Returns true if the token has a known expiry within the next 60 seconds.
    pub fn is_expiring_soon(&self) -> bool {
        let Some(exp) = self.expires_at else {
            return false;
        };
        now_unix_secs() + 60 >= exp
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProviderAuthStoreFile {
    #[serde(default)]
    providers: BTreeMap<String, ProviderTokenRecord>,
}

/// Information about a locally installed provider CLI binary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedCliInfo {
    pub binary: String,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// Unified status snapshot returned to TUI, Desktop UI, and Web UI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthStatus {
    pub provider: String,
    pub auth_method: String,
    pub supported_methods: Vec<String>,
    pub oauth_connected: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    pub cli_credentials_detected: bool,
    pub cli: DetectedCliInfo,
    pub ready: bool,
    pub summary: String,
}

/// Result of testing a provider's active authentication configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConnectionTestResult {
    pub ok: bool,
    pub provider: String,
    pub auth_method: String,
    pub detail: String,
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Path to Mint's provider OAuth token store: `~/.config/mint/provider-auth.json`.
pub fn provider_auth_store_path() -> Result<PathBuf, ProviderAuthError> {
    crate::system::config::mint_config_dir()
        .map(|dir| dir.join("provider-auth.json"))
        .ok_or(ProviderAuthError::ConfigDirUnavailable)
}

fn load_store_from(path: &Path) -> Result<ProviderAuthStoreFile, ProviderAuthError> {
    if !path.is_file() {
        return Ok(ProviderAuthStoreFile::default());
    }
    let raw = std::fs::read_to_string(path)?;
    if raw.trim().is_empty() {
        return Ok(ProviderAuthStoreFile::default());
    }
    Ok(serde_json::from_str(&raw)?)
}

fn save_store_to(path: &Path, store: &ProviderAuthStoreFile) -> Result<(), ProviderAuthError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let body = serde_json::to_string_pretty(store)?;
    std::fs::write(path, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn load_stored_token(provider: &str) -> Option<ProviderTokenRecord> {
    let path = provider_auth_store_path().ok()?;
    load_store_from(&path)
        .ok()?
        .providers
        .remove(provider)
}

pub fn save_stored_token(record: ProviderTokenRecord) -> Result<(), ProviderAuthError> {
    let path = provider_auth_store_path()?;
    let mut store = load_store_from(&path).unwrap_or_default();
    store.providers.insert(record.provider.clone(), record);
    save_store_to(&path, &store)
}

pub fn disconnect_provider_oauth(provider: &str) -> Result<bool, ProviderAuthError> {
    let path = provider_auth_store_path()?;
    let mut store = load_store_from(&path).unwrap_or_default();
    let removed = store.providers.remove(provider).is_some();
    save_store_to(&path, &store)?;
    Ok(removed)
}

/// Returns the configured [`ProviderAuthMethod`] for `provider`.
pub fn auth_method_for_provider(config: &MintConfig, provider: &str) -> ProviderAuthMethod {
    match provider {
        "openai" => ProviderAuthMethod::parse(&config.openai_auth_method),
        "gemini" => ProviderAuthMethod::parse(&config.gemini_auth_method),
        "anthropic" => ProviderAuthMethod::parse(&config.anthropic_auth_method),
        _ => ProviderAuthMethod::ApiKey,
    }
}

/// Returns true if `provider` has usable credentials under its currently selected auth method
/// (or via an imported/stored OAuth token or installed CLI when using non-API-key modes).
pub fn provider_is_configured(config: &MintConfig, provider: &str) -> bool {
    match (provider, auth_method_for_provider(config, provider)) {
        ("openai", ProviderAuthMethod::ApiKey) => {
            !config.openai_api_key.trim().is_empty()
                || std::env::var("OPENAI_API_KEY")
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
        }
        ("openai", ProviderAuthMethod::OAuth) => {
            load_stored_token("openai").is_some() || read_codex_cli_credentials().is_some()
        }
        ("openai", ProviderAuthMethod::Cli) => is_cli_binary_installed("openai"),
        ("gemini", ProviderAuthMethod::ApiKey) => {
            !config.api_key.trim().is_empty()
                || std::env::var("GEMINI_API_KEY")
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
        }
        ("gemini", ProviderAuthMethod::OAuth) => {
            load_stored_token("gemini").is_some() || read_gemini_cli_credentials().is_some()
        }
        ("gemini", ProviderAuthMethod::Cli) => is_cli_binary_installed("gemini"),
        ("anthropic", ProviderAuthMethod::ApiKey) => {
            !config.anthropic_api_key.trim().is_empty()
                || std::env::var("ANTHROPIC_API_KEY")
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
        }
        ("anthropic", ProviderAuthMethod::Cli) => is_cli_binary_installed("anthropic"),
        _ => false,
    }
}

/// Fast, zero-subprocess check for whether a CLI binary exists on `PATH`.
pub fn is_cli_binary_installed(provider: &str) -> bool {
    resolve_installed_cli_binary(provider).is_some()
}

/// Returns candidate CLI binary names for `provider` in priority order.
pub fn cli_binary_candidates_for_provider(provider: &str) -> &'static [&'static str] {
    match provider {
        "openai" => &["codex"],
        "gemini" => &["agy", "gemini"],
        "anthropic" => &["claude"],
        "opencode" => &["opencode"],
        _ => &[],
    }
}

/// Resolves the first installed CLI binary on `PATH` for `provider`.
pub fn resolve_installed_cli_binary(provider: &str) -> Option<(&'static str, PathBuf)> {
    for &binary in cli_binary_candidates_for_provider(provider) {
        if let Some(path) = find_binary_on_path(binary) {
            return Some((binary, path));
        }
    }
    None
}

pub(crate) fn find_binary_on_path_pub(binary: &str) -> Option<PathBuf> {
    find_binary_on_path(binary)
}

fn find_binary_on_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            for ext in ["exe", "cmd", "bat"] {
                let win_candidate = dir.join(format!("{binary}.{ext}"));
                if win_candidate.is_file() {
                    return Some(win_candidate);
                }
            }
        }
    }
    None
}

/// Maps a Mint provider ID to its primary CLI binary name.
pub fn cli_binary_name_for_provider(provider: &str) -> Option<&'static str> {
    cli_binary_candidates_for_provider(provider).first().copied()
}

/// Detects whether any supported CLI binary for `provider` is installed on `PATH`,
/// along with its resolved path and `--version` output (for status/settings views).
pub fn detect_cli_binary(provider: &str) -> DetectedCliInfo {
    let candidates = cli_binary_candidates_for_provider(provider);
    if candidates.is_empty() {
        return DetectedCliInfo {
            binary: String::new(),
            installed: false,
            path: None,
            version: None,
        };
    }

    let Some((binary, resolved_path)) = resolve_installed_cli_binary(provider) else {
        return DetectedCliInfo {
            binary: candidates.join(" / "),
            installed: false,
            path: None,
            version: None,
        };
    };

    let version = Command::new(binary)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        });

    DetectedCliInfo {
        binary: binary.to_string(),
        installed: true,
        path: Some(resolved_path.display().to_string()),
        version,
    }
}

// ---------------------------------------------------------------------------
// External CLI credential auto-detection & import
// ---------------------------------------------------------------------------

fn codex_auth_file_path() -> Option<PathBuf> {
    if let Ok(codex_home) = std::env::var("CODEX_HOME") {
        let trimmed = codex_home.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("auth.json"));
        }
    }
    dirs::home_dir().map(|h| h.join(".codex").join("auth.json"))
}

fn gemini_oauth_file_path() -> Option<PathBuf> {
    if let Ok(gemini_home) = std::env::var("GEMINI_CLI_HOME") {
        let trimmed = gemini_home.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join(".gemini").join("oauth_creds.json"));
        }
    }
    dirs::home_dir().map(|h| h.join(".gemini").join("oauth_creds.json"))
}

/// Reads an existing Codex CLI session from `~/.codex/auth.json`.
pub fn read_codex_cli_credentials() -> Option<ProviderTokenRecord> {
    let path = codex_auth_file_path()?;
    parse_codex_auth_file(&path)
}

pub(crate) fn parse_codex_auth_file(path: &Path) -> Option<ProviderTokenRecord> {
    let raw = std::fs::read_to_string(path).ok()?;
    let json: Value = serde_json::from_str(&raw).ok()?;
    let tokens = json.get("tokens")?;
    let access_token = tokens
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let refresh_token = tokens
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let id_token = tokens.get("id_token").and_then(Value::as_str);

    let (jwt_email, jwt_account_id, jwt_exp) = extract_openai_jwt_claims(
        id_token.unwrap_or(&access_token),
    );
    let account_id = tokens
        .get("account_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(jwt_account_id)
        .or_else(|| extract_openai_jwt_claims(&access_token).1);
    let expires_at = jwt_exp.or_else(|| extract_openai_jwt_claims(&access_token).2);

    Some(ProviderTokenRecord {
        provider: "openai".to_string(),
        access_token,
        refresh_token,
        expires_at,
        account_id,
        email: jwt_email,
        source: "codex_cli".to_string(),
        client_id: Some(OPENAI_CODEX_CLIENT_ID.to_string()),
        client_secret: None,
    })
}

/// Reads an existing Gemini CLI OAuth session from `~/.gemini/oauth_creds.json`.
pub fn read_gemini_cli_credentials() -> Option<ProviderTokenRecord> {
    let path = gemini_oauth_file_path()?;
    parse_gemini_oauth_file(&path)
}

pub(crate) fn parse_gemini_oauth_file(path: &Path) -> Option<ProviderTokenRecord> {
    let raw = std::fs::read_to_string(path).ok()?;
    let json: Value = serde_json::from_str(&raw).ok()?;
    let access_token = json
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let refresh_token = json
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    // Gemini CLI stores `expiry_date` in milliseconds since epoch.
    let expires_at = json
        .get("expiry_date")
        .and_then(Value::as_i64)
        .map(|ms| if ms > 10_000_000_000 { ms / 1000 } else { ms });
    let id_token = json.get("id_token").and_then(Value::as_str);
    let email = id_token.and_then(|tok| decode_jwt_payload(tok).and_then(|v| {
        v.get("email").and_then(Value::as_str).map(str::to_string)
    }));

    Some(ProviderTokenRecord {
        provider: "gemini".to_string(),
        access_token,
        refresh_token,
        expires_at,
        account_id: None,
        email,
        source: "gemini_cli".to_string(),
        client_id: json
            .get("client_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        client_secret: json
            .get("client_secret")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// Explicitly imports credentials from `~/.codex/auth.json` or `~/.gemini/oauth_creds.json`
/// into Mint's own `provider-auth.json` store.
pub fn import_cli_credentials(provider: &str) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let record = match provider {
        "openai" => read_codex_cli_credentials().ok_or_else(|| {
            ProviderAuthError::NotConnected(
                "openai".into(),
                "No Codex CLI session found at ~/.codex/auth.json — run `codex login` or use Sign in with ChatGPT.".into(),
            )
        })?,
        "gemini" => read_gemini_cli_credentials().ok_or_else(|| {
            ProviderAuthError::NotConnected(
                "gemini".into(),
                "No Gemini CLI session found at ~/.gemini/oauth_creds.json — run `gemini` to sign in with Google first.".into(),
            )
        })?,
        other => return Err(ProviderAuthError::UnsupportedProvider(other.into())),
    };
    save_stored_token(record.clone())?;
    Ok(record)
}

// ---------------------------------------------------------------------------
// Token resolution & automatic refresh
// ---------------------------------------------------------------------------

/// Resolves a valid OAuth token for `provider`, checking Mint's store first,
/// falling back to local CLI credentials, and refreshing if expired.
pub async fn resolve_oauth_token(
    client: &reqwest::Client,
    provider: &str,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let mut record = load_stored_token(provider)
        .or_else(|| match provider {
            "openai" => read_codex_cli_credentials(),
            "gemini" => read_gemini_cli_credentials(),
            _ => None,
        })
        .ok_or_else(|| {
            ProviderAuthError::NotConnected(
                provider.into(),
                format!(
                    "Not signed in to {provider} subscription. Run `/auth login {provider}` or sign in via Settings."
                ),
            )
        })?;

    if record.is_expiring_soon() {
        if let Some(refresh_tok) = record.refresh_token.clone() {
            match refresh_oauth_token(client, provider, &record, &refresh_tok).await {
                Ok(refreshed) => {
                    let _ = save_stored_token(refreshed.clone());
                    record = refreshed;
                }
                Err(refresh_err) => {
                    return Err(ProviderAuthError::OAuthFailed(format!(
                        "OAuth session for '{provider}' has expired and could not be refreshed automatically ({refresh_err}). Please sign in again."
                    )));
                }
            }
        } else {
            return Err(ProviderAuthError::OAuthFailed(format!(
                "OAuth session for '{provider}' has expired and has no refresh token. Please sign in again."
            )));
        }
    }

    Ok(record)
}

async fn refresh_oauth_token(
    client: &reqwest::Client,
    provider: &str,
    existing: &ProviderTokenRecord,
    refresh_token: &str,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    match provider {
        "openai" => {
            let resp = client
                .post(OPENAI_OAUTH_TOKEN_URL)
                .form(&[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh_token),
                    (
                        "client_id",
                        existing
                            .client_id
                            .as_deref()
                            .unwrap_or(OPENAI_CODEX_CLIENT_ID),
                    ),
                ])
                .send()
                .await?;
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(ProviderAuthError::OAuthFailed(format!(
                    "OpenAI token refresh failed (HTTP {status}): {body}"
                )));
            }
            let payload: Value = resp.json().await?;
            Ok(token_record_from_openai_response(
                &payload,
                existing.source.clone(),
                Some(refresh_token.to_string()),
            )?)
        }
        "gemini" => {
            let client_id = existing
                .client_id
                .clone()
                .or_else(|| std::env::var("GEMINI_OAUTH_CLIENT_ID").ok())
                .or_else(|| std::env::var("GOOGLE_OAUTH_CLIENT_ID").ok())
                .ok_or_else(|| {
                    ProviderAuthError::OAuthFailed(
                        "Missing Google OAuth client_id for token refresh".into(),
                    )
                })?;
            let mut form = vec![
                ("grant_type", "refresh_token".to_string()),
                ("refresh_token", refresh_token.to_string()),
                ("client_id", client_id.clone()),
            ];
            let client_secret = existing
                .client_secret
                .clone()
                .or_else(|| std::env::var("GEMINI_OAUTH_CLIENT_SECRET").ok())
                .or_else(|| std::env::var("GOOGLE_OAUTH_CLIENT_SECRET").ok());
            if let Some(ref secret) = client_secret {
                if !secret.trim().is_empty() {
                    form.push(("client_secret", secret.clone()));
                }
            }
            let resp = client.post(GOOGLE_OAUTH_TOKEN_URL).form(&form).send().await?;
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(ProviderAuthError::OAuthFailed(format!(
                    "Google token refresh failed (HTTP {status}): {body}"
                )));
            }
            let payload: Value = resp.json().await?;
            Ok(token_record_from_google_response(
                &payload,
                existing.source.clone(),
                Some(refresh_token.to_string()),
                Some(client_id),
                client_secret,
            )?)
        }
        other => Err(ProviderAuthError::UnsupportedProvider(other.into())),
    }
}

// ---------------------------------------------------------------------------
// Interactive PKCE Loopback OAuth Flow
// ---------------------------------------------------------------------------

/// Runs an interactive PKCE S256 OAuth login via a local loopback callback server,
/// opens the system browser to the provider's sign-in page, exchanges the code
/// for tokens, persists them to `~/.config/mint/provider-auth.json`, and returns
/// the resulting [`ProviderTokenRecord`].
pub async fn start_provider_oauth(
    config: &MintConfig,
    provider: &str,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    match provider {
        "openai" => start_openai_codex_oauth().await,
        "gemini" => start_gemini_google_oauth(config).await,
        other => Err(ProviderAuthError::UnsupportedProvider(other.into())),
    }
}

async fn start_openai_codex_oauth() -> Result<ProviderTokenRecord, ProviderAuthError> {
    let listener = TcpListener::bind(("127.0.0.1", OPENAI_OAUTH_CALLBACK_PORT))
        .await
        .map_err(|e| {
            ProviderAuthError::OAuthFailed(format!(
                "Could not bind local OAuth callback port {OPENAI_OAUTH_CALLBACK_PORT} ({e}). Is another login already running?"
            ))
        })?;

    let (verifier, challenge) = generate_pkce_pair();
    let state = Uuid::new_v4().simple().to_string();

    let authorize_url = format!(
        "{OPENAI_OAUTH_AUTH_URL}?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}&id_token_add_organizations=true&codex_cli_simplified_flow=true&originator=mint_agent",
        url_encode(OPENAI_CODEX_CLIENT_ID),
        url_encode(OPENAI_OAUTH_REDIRECT_URI),
        url_encode("openid profile email offline_access"),
        url_encode(&challenge),
        url_encode(&state),
    );

    open_browser_url(&authorize_url);

    let code = wait_for_oauth_callback(listener, &state, Duration::from_secs(180)).await?;

    let client = crate::HTTP_CLIENT.clone();
    let resp = client
        .post(OPENAI_OAUTH_TOKEN_URL)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", OPENAI_OAUTH_REDIRECT_URI),
            ("client_id", OPENAI_CODEX_CLIENT_ID),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(ProviderAuthError::OAuthFailed(format!(
            "Token exchange failed (HTTP {status}): {body}"
        )));
    }

    let payload: Value = resp.json().await?;
    let record = token_record_from_openai_response(&payload, "mint_oauth".to_string(), None)?;
    save_stored_token(record.clone())?;
    Ok(record)
}

async fn start_gemini_google_oauth(
    config: &MintConfig,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let client_id = std::env::var("GEMINI_OAUTH_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::env::var("GOOGLE_OAUTH_CLIENT_ID")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            config
                .extra
                .get("geminiOAuthClientId")
                .or_else(|| config.extra.get("gmailClientId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });

    let Some(client_id) = client_id else {
        // If Gemini CLI credentials already exist on disk, import them seamlessly!
        if let Some(imported) = read_gemini_cli_credentials() {
            save_stored_token(imported.clone())?;
            return Ok(imported);
        }
        return Err(ProviderAuthError::OAuthFailed(
            "No Google OAuth Client ID configured (set GEMINI_OAUTH_CLIENT_ID) and no Gemini CLI session found at ~/.gemini/oauth_creds.json. Run `gemini` CLI once to sign in, then click Import CLI Session, or set GEMINI_OAUTH_CLIENT_ID.".into(),
        ));
    };

    let client_secret = std::env::var("GEMINI_OAUTH_CLIENT_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::env::var("GOOGLE_OAUTH_CLIENT_SECRET")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            config
                .extra
                .get("geminiOAuthClientSecret")
                .or_else(|| config.extra.get("gmailClientSecret"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });

    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let redirect_uri = format!("http://127.0.0.1:{port}/oauth2callback");

    let (verifier, challenge) = generate_pkce_pair();
    let state = Uuid::new_v4().simple().to_string();

    let authorize_url = format!(
        "{GOOGLE_OAUTH_AUTH_URL}?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}&access_type=offline&prompt=consent",
        url_encode(&client_id),
        url_encode(&redirect_uri),
        url_encode("openid email profile https://www.googleapis.com/auth/generative-language.retriever https://www.googleapis.com/auth/cloud-platform"),
        url_encode(&challenge),
        url_encode(&state),
    );

    open_browser_url(&authorize_url);

    let code = wait_for_oauth_callback(listener, &state, Duration::from_secs(180)).await?;

    let mut form = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", client_id.clone()),
        ("code_verifier", verifier),
    ];
    if let Some(ref secret) = client_secret {
        form.push(("client_secret", secret.clone()));
    }

    let client = crate::HTTP_CLIENT.clone();
    let resp = client.post(GOOGLE_OAUTH_TOKEN_URL).form(&form).send().await?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        return Err(ProviderAuthError::OAuthFailed(format!(
            "Google token exchange failed (HTTP {status}): {body}"
        )));
    }

    let payload: Value = resp.json().await?;
    let record = token_record_from_google_response(
        &payload,
        "mint_oauth".to_string(),
        None,
        Some(client_id),
        client_secret,
    )?;
    save_stored_token(record.clone())?;
    Ok(record)
}

async fn wait_for_oauth_callback(
    listener: TcpListener,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, ProviderAuthError> {
    let accept_future = async {
        loop {
            let (mut socket, _) = listener.accept().await?;
            let mut buf = vec![0u8; 8192];
            let n = socket.read(&mut buf).await?;
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");
            let path = first_line.split_whitespace().nth(1).unwrap_or("");
            let Some((_, query)) = path.split_once('?') else {
                let _ = write_html_response(
                    &mut socket,
                    "404 Not Found",
                    "<h3>Waiting for OAuth callback...</h3>",
                )
                .await;
                continue;
            };

            let params = parse_query_params(query);
            if let Some(err) = params.get("error") {
                let desc = params
                    .get("error_description")
                    .cloned()
                    .unwrap_or_else(|| err.clone());
                let _ = write_html_response(
                    &mut socket,
                    "400 Bad Request",
                    &format!("<h2>Sign-in cancelled or failed</h2><p>{desc}</p><p>You can close this tab and return to Mint Agent.</p>"),
                )
                .await;
                return Err(ProviderAuthError::OAuthFailed(desc));
            }

            let Some(code) = params.get("code").filter(|c| !c.is_empty()) else {
                let _ = write_html_response(
                    &mut socket,
                    "400 Bad Request",
                    "<h2>Missing authorization code</h2>",
                )
                .await;
                continue;
            };

            let returned_state = params.get("state").map(String::as_str).unwrap_or("");
            if returned_state != expected_state {
                let _ = write_html_response(
                    &mut socket,
                    "400 Bad Request",
                    "<h2>OAuth state mismatch</h2><p>Please try signing in again from Mint Agent.</p>",
                )
                .await;
                return Err(ProviderAuthError::OAuthFailed("OAuth state mismatch".into()));
            }

            let _ = write_html_response(
                &mut socket,
                "200 OK",
                "<!doctype html><html><body style='font-family:system-ui,-apple-system,sans-serif;padding:40px;text-align:center'><h2>Signed in to Mint Agent</h2><p>Authentication complete. You can close this tab and return to Mint Agent.</p></body></html>",
            )
            .await;

            return Ok(code.clone());
        }
    };

    tokio::time::timeout(timeout, accept_future)
        .await
        .map_err(|_| ProviderAuthError::OAuthTimedOut)?
}

async fn write_html_response(
    socket: &mut tokio::net::TcpStream,
    status: &str,
    html: &str,
) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    socket.write_all(response.as_bytes()).await?;
    socket.flush().await
}

fn open_browser_url(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
}

// ---------------------------------------------------------------------------
// Unified status inspection & connection testing
// ---------------------------------------------------------------------------

/// Returns unified authentication status for all subscription/CLI-capable providers.
pub fn list_provider_auth_statuses(config: &MintConfig) -> Vec<ProviderAuthStatus> {
    ["openai", "gemini", "anthropic", "opencode"]
        .iter()
        .map(|p| provider_auth_status(config, p))
        .collect()
}

pub fn provider_auth_status(config: &MintConfig, provider: &str) -> ProviderAuthStatus {
    let method = auth_method_for_provider(config, provider);
    let cli = detect_cli_binary(provider);
    let stored = load_stored_token(provider);
    let detected_cli_creds = match provider {
        "openai" => read_codex_cli_credentials(),
        "gemini" => read_gemini_cli_credentials(),
        _ => None,
    };
    let effective_oauth = stored.as_ref().or(detected_cli_creds.as_ref());

    let supported_methods = match provider {
        "openai" | "gemini" => vec!["api_key".into(), "oauth".into(), "cli".into()],
        "anthropic" => vec!["api_key".into(), "cli".into()],
        "opencode" => vec!["cli".into()],
        _ => vec!["api_key".into()],
    };

    let has_api_key = match provider {
        "openai" => {
            !config.openai_api_key.trim().is_empty()
                || std::env::var("OPENAI_API_KEY")
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
        }
        "gemini" => {
            !config.api_key.trim().is_empty()
                || std::env::var("GEMINI_API_KEY")
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
        }
        "anthropic" => {
            !config.anthropic_api_key.trim().is_empty()
                || std::env::var("ANTHROPIC_API_KEY")
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false)
        }
        _ => false,
    };

    let oauth_expired_unrefreshable = effective_oauth.is_some_and(|rec| {
        if !rec.is_expiring_soon() {
            return false;
        }
        if rec.refresh_token.is_none() {
            return true;
        }
        if provider == "gemini" {
            let has_client_id = rec.client_id.is_some()
                || std::env::var("GEMINI_OAUTH_CLIENT_ID")
                    .ok()
                    .is_some_and(|v| !v.trim().is_empty())
                || std::env::var("GOOGLE_OAUTH_CLIENT_ID")
                    .ok()
                    .is_some_and(|v| !v.trim().is_empty());
            return !has_client_id;
        }
        false
    });

    let ready = match method {
        ProviderAuthMethod::ApiKey => has_api_key,
        ProviderAuthMethod::OAuth => effective_oauth.is_some() && !oauth_expired_unrefreshable,
        ProviderAuthMethod::Cli => cli.installed,
    };

    let account_label = effective_oauth.and_then(|r| {
        r.email
            .clone()
            .or_else(|| r.account_id.clone())
            .or_else(|| Some("Connected subscription".to_string()))
    });

    let summary = match method {
        ProviderAuthMethod::ApiKey => {
            if has_api_key {
                "Using API Key".to_string()
            } else {
                "API Key not set".to_string()
            }
        }
        ProviderAuthMethod::OAuth => {
            if oauth_expired_unrefreshable {
                let who = effective_oauth
                    .and_then(|r| r.email.as_deref().or(r.account_id.as_deref()))
                    .unwrap_or("session");
                format!(
                    "OAuth token expired ({who}) — re-authenticate via CLI or set GEMINI_OAUTH_CLIENT_ID"
                )
            } else if let Some(rec) = effective_oauth {
                let who = rec
                    .email
                    .as_deref()
                    .or(rec.account_id.as_deref())
                    .unwrap_or("active session");
                format!("Subscription OAuth connected ({who}, via {})", rec.source)
            } else {
                "Subscription OAuth not connected".to_string()
            }
        }
        ProviderAuthMethod::Cli => {
            if cli.installed {
                format!(
                    "CLI Bridge ready ({}{})",
                    cli.binary,
                    cli.version
                        .as_deref()
                        .map(|v| format!(" {v}"))
                        .unwrap_or_default()
                )
            } else {
                format!("CLI binary '{}' not found on PATH", cli.binary)
            }
        }
    };

    ProviderAuthStatus {
        provider: provider.to_string(),
        auth_method: method.as_str().to_string(),
        supported_methods,
        oauth_connected: effective_oauth.is_some() && !oauth_expired_unrefreshable,
        account_label,
        source: effective_oauth.map(|r| r.source.clone()),
        expires_at: effective_oauth.and_then(|r| r.expires_at),
        cli_credentials_detected: detected_cli_creds.is_some(),
        cli,
        ready,
        summary,
    }
}

/// Tests whether the configured provider auth method (or an explicit unsaved
/// `auth_method_override` from the Settings UI) is currently usable.
pub async fn test_provider_connection(
    config: &MintConfig,
    provider: &str,
    auth_method_override: Option<&str>,
) -> ProviderConnectionTestResult {
    let method = auth_method_override
        .filter(|s| !s.trim().is_empty())
        .map(ProviderAuthMethod::parse)
        .unwrap_or_else(|| auth_method_for_provider(config, provider));
    let client = crate::HTTP_CLIENT.clone();

    match (provider, method) {
        ("openai", ProviderAuthMethod::ApiKey) => {
            let key = if config.openai_api_key.trim().is_empty() {
                std::env::var("OPENAI_API_KEY").unwrap_or_default()
            } else {
                config.openai_api_key.clone()
            };
            if key.trim().is_empty() {
                return ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: "OpenAI API Key is empty.".into(),
                };
            }
            match client
                .get("https://api.openai.com/v1/models")
                .bearer_auth(key.trim())
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => ProviderConnectionTestResult {
                    ok: true,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: "Connected to OpenAI API successfully.".into(),
                },
                Ok(resp) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!("OpenAI API returned HTTP {}.", resp.status()),
                },
                Err(e) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!("Connection failed: {e}"),
                },
            }
        }
        ("openai", ProviderAuthMethod::OAuth) => match resolve_oauth_token(&client, "openai").await {
            Ok(rec) => ProviderConnectionTestResult {
                ok: true,
                provider: provider.into(),
                auth_method: method.as_str().into(),
                detail: format!(
                    "ChatGPT Subscription OAuth ready ({}, source: {}).",
                    rec.email
                        .as_deref()
                        .or(rec.account_id.as_deref())
                        .unwrap_or("authenticated"),
                    rec.source
                ),
            },
            Err(e) => ProviderConnectionTestResult {
                ok: false,
                provider: provider.into(),
                auth_method: method.as_str().into(),
                detail: e.to_string(),
            },
        },
        ("gemini", ProviderAuthMethod::ApiKey) => {
            let key = if config.api_key.trim().is_empty() {
                std::env::var("GEMINI_API_KEY").unwrap_or_default()
            } else {
                config.api_key.clone()
            };
            if key.trim().is_empty() {
                return ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: "Gemini API Key is empty.".into(),
                };
            }
            match client
                .get("https://generativelanguage.googleapis.com/v1beta/models")
                .header("x-goog-api-key", key.trim())
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => ProviderConnectionTestResult {
                    ok: true,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: "Connected to Gemini API successfully.".into(),
                },
                Ok(resp) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!("Gemini API returned HTTP {}.", resp.status()),
                },
                Err(e) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!("Connection failed: {e}"),
                },
            }
        }
        ("gemini", ProviderAuthMethod::OAuth) => match resolve_oauth_token(&client, "gemini").await {
            Ok(rec) => ProviderConnectionTestResult {
                ok: true,
                provider: provider.into(),
                auth_method: method.as_str().into(),
                detail: format!(
                    "Google Gemini OAuth ready ({}, source: {}).",
                    rec.email.as_deref().unwrap_or("authenticated"),
                    rec.source
                ),
            },
            Err(e) => ProviderConnectionTestResult {
                ok: false,
                provider: provider.into(),
                auth_method: method.as_str().into(),
                detail: e.to_string(),
            },
        },
        (p, ProviderAuthMethod::Cli) => {
            let cli = detect_cli_binary(p);
            if cli.installed {
                ProviderConnectionTestResult {
                    ok: true,
                    provider: p.into(),
                    auth_method: method.as_str().into(),
                    detail: format!(
                        "Found '{}' at {}{}",
                        cli.binary,
                        cli.path.as_deref().unwrap_or("PATH"),
                        cli.version
                            .as_deref()
                            .map(|v| format!(" ({v})"))
                            .unwrap_or_default()
                    ),
                }
            } else {
                ProviderConnectionTestResult {
                    ok: false,
                    provider: p.into(),
                    auth_method: method.as_str().into(),
                    detail: format!("CLI binary '{}' is not installed on PATH.", cli.binary),
                }
            }
        }
        (p, m) => ProviderConnectionTestResult {
            ok: false,
            provider: p.into(),
            auth_method: m.as_str().into(),
            detail: format!("Connection test is not supported for provider '{p}'."),
        },
    }
}

// ---------------------------------------------------------------------------
// PKCE, JWT, and URL helpers
// ---------------------------------------------------------------------------

pub(crate) fn generate_pkce_pair() -> (String, String) {
    let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    (verifier, challenge)
}

pub(crate) fn decode_jwt_payload(jwt: &str) -> Option<Value> {
    let payload_b64 = jwt.split('.').nth(1)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn extract_openai_jwt_claims(jwt: &str) -> (Option<String>, Option<String>, Option<i64>) {
    let Some(payload) = decode_jwt_payload(jwt) else {
        return (None, None, None);
    };
    let email = payload
        .get("email")
        .and_then(Value::as_str)
        .map(str::to_string);
    let account_id = payload
        .get("https://api.openai.com/auth")
        .and_then(|auth| auth.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let exp = payload.get("exp").and_then(Value::as_i64);
    (email, account_id, exp)
}

fn token_record_from_openai_response(
    payload: &Value,
    source: String,
    fallback_refresh: Option<String>,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let access_token = payload
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ProviderAuthError::OAuthFailed("Response missing access_token".into()))?
        .to_string();
    let refresh_token = payload
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(fallback_refresh);
    let expires_in = payload.get("expires_in").and_then(Value::as_i64);
    let id_token = payload.get("id_token").and_then(Value::as_str);

    let (id_email, id_acct, id_exp) =
        id_token.map(extract_openai_jwt_claims).unwrap_or((None, None, None));
    let (acc_email, acc_acct, acc_exp) = extract_openai_jwt_claims(&access_token);

    let expires_at = expires_in
        .map(|s| now_unix_secs() + s)
        .or(acc_exp)
        .or(id_exp);

    Ok(ProviderTokenRecord {
        provider: "openai".to_string(),
        access_token,
        refresh_token,
        expires_at,
        account_id: id_acct.or(acc_acct),
        email: id_email.or(acc_email),
        source,
        client_id: Some(OPENAI_CODEX_CLIENT_ID.to_string()),
        client_secret: None,
    })
}

fn token_record_from_google_response(
    payload: &Value,
    source: String,
    fallback_refresh: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let access_token = payload
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ProviderAuthError::OAuthFailed("Response missing access_token".into()))?
        .to_string();
    let refresh_token = payload
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or(fallback_refresh);
    let expires_at = payload
        .get("expires_in")
        .and_then(Value::as_i64)
        .map(|s| now_unix_secs() + s);
    let email = payload
        .get("id_token")
        .and_then(Value::as_str)
        .and_then(decode_jwt_payload)
        .and_then(|v| v.get("email").and_then(Value::as_str).map(str::to_string));

    Ok(ProviderTokenRecord {
        provider: "gemini".to_string(),
        access_token,
        refresh_token,
        expires_at,
        account_id: None,
        email,
        source,
        client_id,
        client_secret,
    })
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Ok(hex), Ok(val)) = (
                    std::str::from_utf8(&bytes[i + 1..i + 3]),
                    u8::from_str_radix(
                        std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""),
                        16,
                    ),
                ) {
                    let _ = hex;
                    out.push(val);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_query_params(query: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(url_decode(k), url_decode(v));
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_pair_is_valid_s256() {
        let (verifier, challenge) = generate_pkce_pair();
        assert_eq!(verifier.len(), 64);
        assert!(!challenge.is_empty());
        assert!(!challenge.contains('='));
        let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        assert_eq!(challenge, expected);
    }

    #[test]
    fn jwt_claim_extraction_reads_email_and_chatgpt_account_id() {
        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256"}"#);
        let payload = URL_SAFE_NO_PAD.encode(
            r#"{"email":"user@example.com","exp":1900000000,"https://api.openai.com/auth":{"chatgpt_account_id":"acct_123"}}"#,
        );
        let jwt = format!("{header}.{payload}.sig");
        let (email, acct, exp) = extract_openai_jwt_claims(&jwt);
        assert_eq!(email.as_deref(), Some("user@example.com"));
        assert_eq!(acct.as_deref(), Some("acct_123"));
        assert_eq!(exp, Some(1900000000));
    }

    #[test]
    fn parses_codex_and_gemini_cli_credential_files() {
        let dir = std::env::temp_dir().join(format!("mint_pauth_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let codex_file = dir.join("codex_auth.json");
        std::fs::write(
            &codex_file,
            r#"{"tokens":{"access_token":"tok_abc","refresh_token":"ref_xyz","account_id":"acct_codex"}}"#,
        )
        .unwrap();
        let codex = parse_codex_auth_file(&codex_file).expect("should parse codex auth");
        assert_eq!(codex.provider, "openai");
        assert_eq!(codex.access_token, "tok_abc");
        assert_eq!(codex.refresh_token.as_deref(), Some("ref_xyz"));
        assert_eq!(codex.account_id.as_deref(), Some("acct_codex"));
        assert_eq!(codex.source, "codex_cli");

        let gemini_file = dir.join("gemini_oauth.json");
        std::fs::write(
            &gemini_file,
            r#"{"access_token":"gem_tok","refresh_token":"gem_ref","expiry_date":1900000000000}"#,
        )
        .unwrap();
        let gemini = parse_gemini_oauth_file(&gemini_file).expect("should parse gemini oauth");
        assert_eq!(gemini.provider, "gemini");
        assert_eq!(gemini.access_token, "gem_tok");
        assert_eq!(gemini.expires_at, Some(1900000000));
        assert_eq!(gemini.source, "gemini_cli");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_roundtrip_persists_and_loads_tokens() {
        let dir = std::env::temp_dir().join(format!("mint_pauth_store_{}", Uuid::new_v4()));
        let store_path = dir.join("provider-auth.json");
        let mut store = ProviderAuthStoreFile::default();
        store.providers.insert(
            "openai".into(),
            ProviderTokenRecord {
                provider: "openai".into(),
                access_token: "secret_tok".into(),
                refresh_token: Some("secret_ref".into()),
                expires_at: Some(2000000000),
                account_id: Some("acct_1".into()),
                email: Some("dev@mint.local".into()),
                source: "mint_oauth".into(),
                client_id: Some(OPENAI_CODEX_CLIENT_ID.into()),
                client_secret: None,
            },
        );
        save_store_to(&store_path, &store).unwrap();
        let loaded = load_store_from(&store_path).unwrap();
        assert_eq!(loaded.providers.get("openai").unwrap().access_token, "secret_tok");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auth_method_parsing_handles_aliases() {
        assert_eq!(ProviderAuthMethod::parse("api_key"), ProviderAuthMethod::ApiKey);
        assert_eq!(ProviderAuthMethod::parse("oauth"), ProviderAuthMethod::OAuth);
        assert_eq!(ProviderAuthMethod::parse("chatgpt"), ProviderAuthMethod::OAuth);
        assert_eq!(ProviderAuthMethod::parse("cli"), ProviderAuthMethod::Cli);
        assert_eq!(ProviderAuthMethod::parse("codex"), ProviderAuthMethod::Cli);
        assert_eq!(ProviderAuthMethod::parse(""), ProviderAuthMethod::ApiKey);
    }
}
