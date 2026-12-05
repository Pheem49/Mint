//! Provider-level OAuth subscription & CLI-bridge credential manager.
//!
//! Deep module sitting behind a small interface so `agent/chat`, `/auth`,
//! Tauri Desktop IPC, and the Web API server share one authoritative source
//! of truth for provider authentication state, token storage, token refresh,
//! PKCE loopback login, and local CLI detection.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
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
const OPENAI_WHAM_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

const GOOGLE_OAUTH_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_OAUTH_REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
const GEMINI_MODELS_PROBE_URL: &str =
    "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1";
const ANTHROPIC_MODELS_PROBE_URL: &str = "https://api.anthropic.com/v1/models";
const OAUTH_SESSION_TTL_SECS: i64 = 600;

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

/// Metadata returned when initiating a split/remote-friendly OAuth session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OAuthSessionStart {
    pub session_id: String,
    pub provider: String,
    pub authorize_url: String,
    pub redirect_uri: String,
    pub expires_at: i64,
    pub loopback_active: bool,
}

/// Polling state for a pending OAuth session started via [`begin_provider_oauth_session`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum OAuthSessionPollResult {
    Pending {
        #[serde(rename = "expiresAt")]
        expires_at: i64,
    },
    Completed {
        record: ProviderTokenRecord,
    },
    Failed {
        error: String,
    },
    NotFound,
}

/// Outcome of disconnecting (and best-effort revoking) a provider OAuth session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDisconnectResult {
    pub removed_local: bool,
    pub revoked_remotely: bool,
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

/// Disconnects a stored Mint OAuth session and performs best-effort remote token
/// revocation when the provider exposes a standard revocation endpoint (Google).
pub async fn disconnect_and_revoke_provider_oauth(
    client: &reqwest::Client,
    provider: &str,
) -> Result<ProviderDisconnectResult, ProviderAuthError> {
    let path = provider_auth_store_path()?;
    disconnect_and_revoke_internal(client, provider, &path, None).await
}

async fn disconnect_and_revoke_internal(
    client: &reqwest::Client,
    provider: &str,
    store_path: &Path,
    revoke_url_override: Option<&str>,
) -> Result<ProviderDisconnectResult, ProviderAuthError> {
    let mut store = load_store_from(store_path).unwrap_or_default();
    let existing = store.providers.remove(provider);
    let removed_local = existing.is_some();
    save_store_to(store_path, &store)?;

    let mut revoked_remotely = false;
    if provider == "gemini" {
        if let Some(rec) = existing {
            let token_to_revoke = rec
                .refresh_token
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&rec.access_token);
            let revoke_url = revoke_url_override.unwrap_or(GOOGLE_OAUTH_REVOKE_URL);
            let revoke_res = client
                .post(revoke_url)
                .timeout(Duration::from_secs(5))
                .form(&[("token", token_to_revoke)])
                .send()
                .await;
            if let Ok(resp) = revoke_res {
                if resp.status().is_success() {
                    revoked_remotely = true;
                }
            }
        }
    }

    let detail = match (removed_local, revoked_remotely) {
        (true, true) => format!("Disconnected **{provider}** and revoked token remotely."),
        (true, false) if provider == "gemini" => format!(
            "Disconnected local **{provider}** session (remote revocation could not be confirmed)."
        ),
        (true, false) => format!("Disconnected stored OAuth session for **{provider}**."),
        (false, _) => format!("No Mint-stored OAuth session found for **{provider}**."),
    };

    Ok(ProviderDisconnectResult {
        removed_local,
        revoked_remotely,
        detail,
    })
}

/// Explicitly forces a locked refresh of the active OAuth token for `provider`.
pub async fn refresh_provider_oauth_now(
    client: &reqwest::Client,
    provider: &str,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    force_refresh_oauth_token(client, provider, None).await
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
// Token resolution, per-provider refresh lock & automatic 401 retry
// ---------------------------------------------------------------------------

static REFRESH_LOCKS: OnceLock<std::sync::Mutex<BTreeMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    OnceLock::new();

fn provider_refresh_lock(provider: &str) -> Arc<tokio::sync::Mutex<()>> {
    let map = REFRESH_LOCKS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .entry(provider.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

fn load_effective_token_from(
    store_path: Option<&Path>,
    provider: &str,
    allow_cli_fallback: bool,
) -> Option<ProviderTokenRecord> {
    let stored = store_path
        .and_then(|p| load_store_from(p).ok())
        .and_then(|mut s| s.providers.remove(provider));
    if stored.is_some() {
        return stored;
    }
    if allow_cli_fallback {
        match provider {
            "openai" => read_codex_cli_credentials(),
            "gemini" => read_gemini_cli_credentials(),
            _ => None,
        }
    } else {
        None
    }
}

fn save_token_to_store(
    store_path: &Path,
    record: ProviderTokenRecord,
) -> Result<(), ProviderAuthError> {
    let mut store = load_store_from(store_path).unwrap_or_default();
    store.providers.insert(record.provider.clone(), record);
    save_store_to(store_path, &store)
}

/// Resolves a valid OAuth token for `provider`, checking Mint's store first,
/// falling back to local CLI credentials, and refreshing under a per-provider
/// async lock if expired or expiring soon.
pub async fn resolve_oauth_token(
    client: &reqwest::Client,
    provider: &str,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let store_path = provider_auth_store_path().ok();
    resolve_oauth_token_internal(
        client,
        provider,
        store_path.as_deref(),
        true,
        false,
        None,
        None,
    )
    .await
}

/// Forces a token refresh for `provider` (e.g. after receiving HTTP 401),
/// serialized by the per-provider async lock. If another concurrent caller
/// already refreshed and persisted a different, non-expiring token while this
/// caller was waiting for the lock, that fresher token is returned directly
/// without issuing a duplicate refresh request.
pub async fn force_refresh_oauth_token(
    client: &reqwest::Client,
    provider: &str,
    failed_access_token: Option<&str>,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let store_path = provider_auth_store_path().ok();
    resolve_oauth_token_internal(
        client,
        provider,
        store_path.as_deref(),
        true,
        true,
        failed_access_token,
        None,
    )
    .await
}

/// Resolves an OAuth token for `provider`, sends the request built by
/// `build_request`, and if the upstream responds with `401 Unauthorized`,
/// performs a locked force-refresh and retries the request exactly once.
pub async fn send_with_oauth_retry<F>(
    client: &reqwest::Client,
    provider: &str,
    build_request: F,
) -> Result<(reqwest::Response, ProviderTokenRecord), ProviderAuthError>
where
    F: FnMut(&ProviderTokenRecord) -> reqwest::RequestBuilder,
{
    let store_path = provider_auth_store_path().ok();
    send_with_oauth_retry_internal(
        client,
        provider,
        store_path.as_deref(),
        true,
        None,
        build_request,
    )
    .await
}

async fn send_with_oauth_retry_internal<F>(
    client: &reqwest::Client,
    provider: &str,
    store_path: Option<&Path>,
    allow_cli_fallback: bool,
    token_url_override: Option<&str>,
    mut build_request: F,
) -> Result<(reqwest::Response, ProviderTokenRecord), ProviderAuthError>
where
    F: FnMut(&ProviderTokenRecord) -> reqwest::RequestBuilder,
{
    let record = resolve_oauth_token_internal(
        client,
        provider,
        store_path,
        allow_cli_fallback,
        false,
        None,
        token_url_override,
    )
    .await?;
    let resp = build_request(&record).send().await?;
    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        if let Ok(refreshed) = resolve_oauth_token_internal(
            client,
            provider,
            store_path,
            allow_cli_fallback,
            true,
            Some(&record.access_token),
            token_url_override,
        )
        .await
        {
            let retry_resp = build_request(&refreshed).send().await?;
            return Ok((retry_resp, refreshed));
        }
    }
    Ok((resp, record))
}

async fn resolve_oauth_token_internal(
    client: &reqwest::Client,
    provider: &str,
    store_path: Option<&Path>,
    allow_cli_fallback: bool,
    force_refresh: bool,
    failed_access_token: Option<&str>,
    token_url_override: Option<&str>,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let initial = load_effective_token_from(store_path, provider, allow_cli_fallback).ok_or_else(
        || {
            ProviderAuthError::NotConnected(
                provider.into(),
                format!(
                    "Not signed in to {provider} subscription. Run `/auth login {provider}` or sign in via Settings."
                ),
            )
        },
    )?;

    // Fast path: token is fresh and caller did not request a forced refresh.
    if !force_refresh && !initial.is_expiring_soon() {
        return Ok(initial);
    }

    // Slow path: serialize refreshes per provider and re-check disk after acquiring the lock.
    let lock = provider_refresh_lock(provider);
    let _guard = lock.lock().await;

    let current =
        load_effective_token_from(store_path, provider, allow_cli_fallback).unwrap_or(initial);

    if !force_refresh && !current.is_expiring_soon() {
        return Ok(current);
    }
    if force_refresh
        && failed_access_token.is_some_and(|old| !old.is_empty() && current.access_token != old)
        && !current.is_expiring_soon()
    {
        return Ok(current);
    }

    let Some(refresh_tok) = current.refresh_token.clone() else {
        return Err(ProviderAuthError::OAuthFailed(format!(
            "OAuth session for '{provider}' has expired and has no refresh token. Please sign in again."
        )));
    };

    match refresh_oauth_token(client, provider, &current, &refresh_tok, token_url_override).await {
        Ok(refreshed) => {
            if let Some(path) = store_path {
                let _ = save_token_to_store(path, refreshed.clone());
            } else {
                let _ = save_stored_token(refreshed.clone());
            }
            Ok(refreshed)
        }
        Err(refresh_err) => Err(ProviderAuthError::OAuthFailed(format!(
            "OAuth session for '{provider}' has expired and could not be refreshed automatically ({refresh_err}). Please sign in again."
        ))),
    }
}

async fn refresh_oauth_token(
    client: &reqwest::Client,
    provider: &str,
    existing: &ProviderTokenRecord,
    refresh_token: &str,
    token_url_override: Option<&str>,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    match provider {
        "openai" => {
            let token_url = token_url_override.unwrap_or(OPENAI_OAUTH_TOKEN_URL);
            let resp = client
                .post(token_url)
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
            let token_url = token_url_override.unwrap_or(GOOGLE_OAUTH_TOKEN_URL);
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
            let resp = client.post(token_url).form(&form).send().await?;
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
// Split / Remote-Friendly OAuth Session Manager + Manual Callback Paste
// ---------------------------------------------------------------------------

struct PendingOAuthSession {
    provider: String,
    verifier: String,
    expected_state: String,
    redirect_uri: String,
    client_id: Option<String>,
    client_secret: Option<String>,
    token_url_override: Option<String>,
    store_path_override: Option<PathBuf>,
    expires_at: i64,
    outcome: Option<Result<ProviderTokenRecord, String>>,
    cancel_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

static PENDING_OAUTH_SESSIONS: OnceLock<tokio::sync::Mutex<BTreeMap<String, PendingOAuthSession>>> =
    OnceLock::new();

fn pending_sessions() -> &'static tokio::sync::Mutex<BTreeMap<String, PendingOAuthSession>> {
    PENDING_OAUTH_SESSIONS.get_or_init(|| tokio::sync::Mutex::new(BTreeMap::new()))
}

fn prune_expired_sessions(map: &mut BTreeMap<String, PendingOAuthSession>) {
    let now = now_unix_secs();
    map.retain(|_, session| session.expires_at > now || session.outcome.is_some());
}

fn resolve_google_oauth_client(config: &MintConfig) -> (Option<String>, Option<String>) {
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

    (client_id, client_secret)
}

async fn exchange_oauth_code(
    provider: &str,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
    client_id: Option<&str>,
    client_secret: Option<&str>,
    token_url_override: Option<&str>,
    store_path_override: Option<&Path>,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let client = crate::HTTP_CLIENT.clone();
    let record = match provider {
        "openai" => {
            let token_url = token_url_override.unwrap_or(OPENAI_OAUTH_TOKEN_URL);
            let resp = client
                .post(token_url)
                .form(&[
                    ("grant_type", "authorization_code"),
                    ("code", code),
                    ("redirect_uri", redirect_uri),
                    ("client_id", client_id.unwrap_or(OPENAI_CODEX_CLIENT_ID)),
                    ("code_verifier", verifier),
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
            token_record_from_openai_response(&payload, "mint_oauth".to_string(), None)?
        }
        "gemini" => {
            let cid = client_id.ok_or_else(|| {
                ProviderAuthError::OAuthFailed("Missing Google OAuth client_id".into())
            })?;
            let token_url = token_url_override.unwrap_or(GOOGLE_OAUTH_TOKEN_URL);
            let mut form = vec![
                ("grant_type", "authorization_code".to_string()),
                ("code", code.to_string()),
                ("redirect_uri", redirect_uri.to_string()),
                ("client_id", cid.to_string()),
                ("code_verifier", verifier.to_string()),
            ];
            if let Some(secret) = client_secret.filter(|s| !s.trim().is_empty()) {
                form.push(("client_secret", secret.to_string()));
            }
            let resp = client.post(token_url).form(&form).send().await?;
            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(ProviderAuthError::OAuthFailed(format!(
                    "Google token exchange failed (HTTP {status}): {body}"
                )));
            }
            let payload: Value = resp.json().await?;
            token_record_from_google_response(
                &payload,
                "mint_oauth".to_string(),
                None,
                Some(cid.to_string()),
                client_secret.map(str::to_string),
            )?
        }
        other => return Err(ProviderAuthError::UnsupportedProvider(other.into())),
    };

    if let Some(path) = store_path_override {
        save_token_to_store(path, record.clone())?;
    } else {
        save_stored_token(record.clone())?;
    }
    Ok(record)
}

/// Parses a user-pasted OAuth callback URL (e.g. `http://localhost:1455/auth/callback?code=...&state=...`)
/// or raw authorization code, validating CSRF `state` when query parameters are present.
pub(crate) fn parse_manual_callback_input(
    input: &str,
    expected_state: &str,
) -> Result<String, ProviderAuthError> {
    let trimmed = input.trim().trim_matches('"').trim_matches('\'');
    if trimmed.is_empty() {
        return Err(ProviderAuthError::OAuthFailed(
            "Callback URL or authorization code is empty.".into(),
        ));
    }

    let query_opt = if let Some((_, q)) = trimmed.split_once('?') {
        Some(q.split('#').next().unwrap_or(q))
    } else if trimmed.contains("code=") || trimmed.contains("error=") {
        Some(trimmed.split('#').next().unwrap_or(trimmed))
    } else {
        None
    };

    if let Some(query) = query_opt {
        let params = parse_query_params(query);
        if let Some(err) = params.get("error") {
            let desc = params
                .get("error_description")
                .cloned()
                .unwrap_or_else(|| err.clone());
            return Err(ProviderAuthError::OAuthFailed(desc));
        }
        let code = params
            .get("code")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ProviderAuthError::OAuthFailed(
                    "Pasted callback URL does not contain a `code` parameter.".into(),
                )
            })?;
        if let Some(returned_state) = params.get("state") {
            if returned_state != expected_state {
                return Err(ProviderAuthError::OAuthFailed(
                    "OAuth state mismatch — please start a fresh sign-in session.".into(),
                ));
            }
        }
        return Ok(code.to_string());
    }

    // Raw authorization code fallback (bound by PKCE code_verifier on exchange).
    Ok(trimmed.to_string())
}

/// Starts a split/remote-friendly PKCE OAuth session that works for local browsers,
/// remote Web UIs, and headless/SSH terminals.
///
/// Spawns a best-effort local loopback listener in the background so local sign-in
/// completes automatically, while returning `authorize_url` + `session_id` so remote
/// clients can open the URL locally and finish via [`complete_provider_oauth_manual`].
pub async fn begin_provider_oauth_session(
    config: &MintConfig,
    provider: &str,
    open_browser: bool,
) -> Result<OAuthSessionStart, ProviderAuthError> {
    begin_provider_oauth_session_internal(config, provider, open_browser, None, None).await
}

async fn begin_provider_oauth_session_internal(
    config: &MintConfig,
    provider: &str,
    open_browser: bool,
    token_url_override: Option<String>,
    store_path_override: Option<PathBuf>,
) -> Result<OAuthSessionStart, ProviderAuthError> {
    let (verifier, challenge) = generate_pkce_pair();
    let state = Uuid::new_v4().simple().to_string();
    let session_id = Uuid::new_v4().simple().to_string();
    let expires_at = now_unix_secs() + OAUTH_SESSION_TTL_SECS;

    let (authorize_url, redirect_uri, listener_opt, client_id, client_secret) = match provider {
        "openai" => {
            let listener_opt = TcpListener::bind(("127.0.0.1", OPENAI_OAUTH_CALLBACK_PORT))
                .await
                .ok();
            let url = format!(
                "{OPENAI_OAUTH_AUTH_URL}?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}&id_token_add_organizations=true&codex_cli_simplified_flow=true&originator=mint_agent",
                url_encode(OPENAI_CODEX_CLIENT_ID),
                url_encode(OPENAI_OAUTH_REDIRECT_URI),
                url_encode("openid profile email offline_access"),
                url_encode(&challenge),
                url_encode(&state),
            );
            (
                url,
                OPENAI_OAUTH_REDIRECT_URI.to_string(),
                listener_opt,
                Some(OPENAI_CODEX_CLIENT_ID.to_string()),
                None,
            )
        }
        "gemini" => {
            let (client_id, client_secret) = resolve_google_oauth_client(config);
            let Some(cid) = client_id else {
                return Err(ProviderAuthError::OAuthFailed(
                    "No Google OAuth Client ID configured (set GEMINI_OAUTH_CLIENT_ID) — run `gemini` CLI once to sign in and use Import CLI Session, or configure a Google OAuth Client ID.".into(),
                ));
            };
            let listener_opt = TcpListener::bind(("127.0.0.1", 0)).await.ok();
            let port = listener_opt
                .as_ref()
                .and_then(|l| l.local_addr().ok())
                .map(|a| a.port())
                .unwrap_or(8085);
            let redirect_uri = format!("http://127.0.0.1:{port}/oauth2callback");
            let url = format!(
                "{GOOGLE_OAUTH_AUTH_URL}?response_type=code&client_id={}&redirect_uri={}&scope={}&code_challenge={}&code_challenge_method=S256&state={}&access_type=offline&prompt=consent",
                url_encode(&cid),
                url_encode(&redirect_uri),
                url_encode("openid email profile https://www.googleapis.com/auth/generative-language.retriever https://www.googleapis.com/auth/cloud-platform"),
                url_encode(&challenge),
                url_encode(&state),
            );
            (url, redirect_uri, listener_opt, Some(cid), client_secret)
        }
        other => return Err(ProviderAuthError::UnsupportedProvider(other.into())),
    };

    let loopback_active = listener_opt.is_some();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();

    {
        let mut sessions = pending_sessions().lock().await;
        prune_expired_sessions(&mut sessions);
        sessions.insert(
            session_id.clone(),
            PendingOAuthSession {
                provider: provider.to_string(),
                verifier: verifier.clone(),
                expected_state: state.clone(),
                redirect_uri: redirect_uri.clone(),
                client_id: client_id.clone(),
                client_secret: client_secret.clone(),
                token_url_override: token_url_override.clone(),
                store_path_override: store_path_override.clone(),
                expires_at,
                outcome: None,
                cancel_tx: Some(cancel_tx),
            },
        );
    }

    if let Some(listener) = listener_opt {
        let sid = session_id.clone();
        let prov = provider.to_string();
        let redir = redirect_uri.clone();
        let cid = client_id.clone();
        let csec = client_secret.clone();
        tokio::spawn(async move {
            let wait_res = tokio::select! {
                _ = cancel_rx => return,
                res = wait_for_oauth_callback(listener, &state, Duration::from_secs(OAUTH_SESSION_TTL_SECS as u64)) => res,
            };
            let outcome = match wait_res {
                Ok(code) => exchange_oauth_code(
                    &prov,
                    &code,
                    &verifier,
                    &redir,
                    cid.as_deref(),
                    csec.as_deref(),
                    token_url_override.as_deref(),
                    store_path_override.as_deref(),
                )
                .await
                .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let mut sessions = pending_sessions().lock().await;
            if let Some(sess) = sessions.get_mut(&sid) {
                if sess.outcome.is_none() {
                    sess.outcome = Some(outcome);
                }
            }
        });
    }

    if open_browser {
        open_browser_url(&authorize_url);
    }

    Ok(OAuthSessionStart {
        session_id,
        provider: provider.to_string(),
        authorize_url,
        redirect_uri,
        expires_at,
        loopback_active,
    })
}

/// Polls a pending OAuth session started with [`begin_provider_oauth_session`].
/// Consumes and removes the session once it reaches `Completed` or `Failed`.
pub async fn poll_provider_oauth_session(session_id: &str) -> OAuthSessionPollResult {
    let mut sessions = pending_sessions().lock().await;
    prune_expired_sessions(&mut sessions);
    let Some(sess) = sessions.get(session_id) else {
        return OAuthSessionPollResult::NotFound;
    };
    if sess.outcome.is_some() {
        let removed = sessions.remove(session_id).unwrap();
        return match removed.outcome.unwrap() {
            Ok(record) => OAuthSessionPollResult::Completed { record },
            Err(error) => OAuthSessionPollResult::Failed { error },
        };
    }
    OAuthSessionPollResult::Pending {
        expires_at: sess.expires_at,
    }
}

/// Completes a pending OAuth session using a user-pasted callback URL or raw
/// authorization code, cancelling any background loopback listener.
pub async fn complete_provider_oauth_manual(
    session_id: &str,
    callback_input: &str,
) -> Result<ProviderTokenRecord, ProviderAuthError> {
    let session = {
        let mut sessions = pending_sessions().lock().await;
        prune_expired_sessions(&mut sessions);
        let Some(sess) = sessions.get(session_id) else {
            return Err(ProviderAuthError::OAuthFailed(
                "OAuth session not found or has expired. Please start sign-in again.".into(),
            ));
        };
        if let Some(Ok(existing_rec)) = &sess.outcome {
            let rec = existing_rec.clone();
            sessions.remove(session_id);
            return Ok(rec);
        }
        // Validate callback input before removing the session so a typo lets the user retry.
        let code = parse_manual_callback_input(callback_input, &sess.expected_state)?;
        let mut removed = sessions.remove(session_id).unwrap();
        if let Some(tx) = removed.cancel_tx.take() {
            let _ = tx.send(());
        }
        (removed, code)
    };

    let (sess, code) = session;
    exchange_oauth_code(
        &sess.provider,
        &code,
        &sess.verifier,
        &sess.redirect_uri,
        sess.client_id.as_deref(),
        sess.client_secret.as_deref(),
        sess.token_url_override.as_deref(),
        sess.store_path_override.as_deref(),
    )
    .await
}

// ---------------------------------------------------------------------------
// Interactive PKCE Loopback OAuth Flow (Blocking Convenience Wrapper)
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
        ("openai", ProviderAuthMethod::OAuth) => {
            match send_with_oauth_retry(&client, "openai", |rec| {
                let mut req = client
                    .get(OPENAI_WHAM_USAGE_URL)
                    .bearer_auth(&rec.access_token)
                    .header("originator", "mint_agent");
                if let Some(acct) = rec.account_id.as_deref().filter(|s| !s.trim().is_empty()) {
                    req = req.header("chatgpt-account-id", acct);
                }
                req
            })
            .await
            {
                Ok((resp, rec)) if resp.status().is_success() => ProviderConnectionTestResult {
                    ok: true,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!(
                        "ChatGPT Subscription OAuth verified ({}, source: {}).",
                        rec.email
                            .as_deref()
                            .or(rec.account_id.as_deref())
                            .unwrap_or("authenticated"),
                        rec.source
                    ),
                },
                Ok((resp, _)) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!(
                        "ChatGPT Subscription OAuth probe failed (HTTP {}). Please sign in again.",
                        resp.status()
                    ),
                },
                Err(e) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: e.to_string(),
                },
            }
        }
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
        ("gemini", ProviderAuthMethod::OAuth) => {
            match send_with_oauth_retry(&client, "gemini", |rec| {
                client
                    .get(GEMINI_MODELS_PROBE_URL)
                    .bearer_auth(&rec.access_token)
            })
            .await
            {
                Ok((resp, rec)) if resp.status().is_success() => ProviderConnectionTestResult {
                    ok: true,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!(
                        "Google Gemini OAuth verified ({}, source: {}).",
                        rec.email.as_deref().unwrap_or("authenticated"),
                        rec.source
                    ),
                },
                Ok((resp, _)) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!(
                        "Google Gemini OAuth probe failed (HTTP {}). Please sign in again.",
                        resp.status()
                    ),
                },
                Err(e) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: e.to_string(),
                },
            }
        }
        ("anthropic", ProviderAuthMethod::ApiKey) => {
            let key = if config.anthropic_api_key.trim().is_empty() {
                std::env::var("ANTHROPIC_API_KEY").unwrap_or_default()
            } else {
                config.anthropic_api_key.clone()
            };
            if key.trim().is_empty() {
                return ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: "Anthropic API Key is empty.".into(),
                };
            }
            match client
                .get(ANTHROPIC_MODELS_PROBE_URL)
                .header("x-api-key", key.trim())
                .header("anthropic-version", "2023-06-01")
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => ProviderConnectionTestResult {
                    ok: true,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: "Connected to Anthropic API successfully.".into(),
                },
                Ok(resp) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!("Anthropic API returned HTTP {}.", resp.status()),
                },
                Err(e) => ProviderConnectionTestResult {
                    ok: false,
                    provider: provider.into(),
                    auth_method: method.as_str().into(),
                    detail: format!("Connection failed: {e}"),
                },
            }
        }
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

    async fn spawn_mock_oauth_server(
        refresh_hits: Arc<std::sync::atomic::AtomicUsize>,
        api_hits: Arc<std::sync::atomic::AtomicUsize>,
        always_401_on_api: bool,
    ) -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let refresh_hits = refresh_hits.clone();
                let api_hits = api_hits.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let first_line = req.lines().next().unwrap_or("");
                    if first_line.starts_with("POST /token") {
                        let count =
                            refresh_hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                        tokio::time::sleep(Duration::from_millis(60)).await;
                        let body = format!(
                            r#"{{"access_token":"fresh_tok_{count}","refresh_token":"ref_{count}","expires_in":3600}}"#
                        );
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else if first_line.starts_with("GET /probe") {
                        api_hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        let has_fresh = req.contains("Bearer fresh_tok_");
                        let (status, body) = if !always_401_on_api && has_fresh {
                            ("200 OK", r#"{"ok":true}"#)
                        } else {
                            ("401 Unauthorized", r#"{"error":"expired"}"#)
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = socket.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn concurrent_refresh_acquires_lock_and_avoids_duplicate_refresh() {
        let dir = std::env::temp_dir().join(format!("mint_pauth_lock_{}", Uuid::new_v4()));
        let store_path = dir.join("provider-auth.json");
        let expired = ProviderTokenRecord {
            provider: "openai".into(),
            access_token: "stale_tok".into(),
            refresh_token: Some("ref_0".into()),
            expires_at: Some(now_unix_secs() - 10),
            account_id: Some("acct_1".into()),
            email: Some("dev@mint.local".into()),
            source: "mint_oauth".into(),
            client_id: Some(OPENAI_CODEX_CLIENT_ID.into()),
            client_secret: None,
        };
        save_token_to_store(&store_path, expired).unwrap();

        let refresh_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let api_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let base_url = spawn_mock_oauth_server(refresh_hits.clone(), api_hits, false).await;
        let token_url = format!("{base_url}/token");

        let client = reqwest::Client::new();
        let mut handles = Vec::new();
        for _ in 0..5 {
            let c = client.clone();
            let p = store_path.clone();
            let u = token_url.clone();
            handles.push(tokio::spawn(async move {
                resolve_oauth_token_internal(&c, "openai", Some(&p), false, false, None, Some(&u))
                    .await
                    .unwrap()
            }));
        }

        for h in handles {
            let rec = h.await.unwrap();
            assert_eq!(rec.access_token, "fresh_tok_1");
        }
        assert_eq!(
            refresh_hits.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "concurrent callers should coalesce into a single refresh request"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn send_with_oauth_retry_refreshes_once_on_401_and_succeeds() {
        let dir = std::env::temp_dir().join(format!("mint_pauth_401_ok_{}", Uuid::new_v4()));
        let store_path = dir.join("provider-auth.json");
        // Token appears unexpired locally, but server rejects it with 401.
        let initial = ProviderTokenRecord {
            provider: "openai".into(),
            access_token: "revoked_tok".into(),
            refresh_token: Some("ref_0".into()),
            expires_at: Some(now_unix_secs() + 3600),
            account_id: None,
            email: None,
            source: "mint_oauth".into(),
            client_id: Some(OPENAI_CODEX_CLIENT_ID.into()),
            client_secret: None,
        };
        save_token_to_store(&store_path, initial).unwrap();

        let refresh_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let api_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let base_url =
            spawn_mock_oauth_server(refresh_hits.clone(), api_hits.clone(), false).await;
        let token_url = format!("{base_url}/token");
        let probe_url = format!("{base_url}/probe");

        let client = reqwest::Client::new();
        let (resp, rec) = send_with_oauth_retry_internal(
            &client,
            "openai",
            Some(&store_path),
            false,
            Some(&token_url),
            |r| client.get(&probe_url).bearer_auth(&r.access_token),
        )
        .await
        .unwrap();

        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        assert_eq!(rec.access_token, "fresh_tok_1");
        assert_eq!(refresh_hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(api_hits.load(std::sync::atomic::Ordering::SeqCst), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn send_with_oauth_retry_does_not_loop_if_retry_also_returns_401() {
        let dir = std::env::temp_dir().join(format!("mint_pauth_401_loop_{}", Uuid::new_v4()));
        let store_path = dir.join("provider-auth.json");
        let initial = ProviderTokenRecord {
            provider: "openai".into(),
            access_token: "revoked_tok".into(),
            refresh_token: Some("ref_0".into()),
            expires_at: Some(now_unix_secs() + 3600),
            account_id: None,
            email: None,
            source: "mint_oauth".into(),
            client_id: Some(OPENAI_CODEX_CLIENT_ID.into()),
            client_secret: None,
        };
        save_token_to_store(&store_path, initial).unwrap();

        let refresh_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let api_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let base_url =
            spawn_mock_oauth_server(refresh_hits.clone(), api_hits.clone(), true).await;
        let token_url = format!("{base_url}/token");
        let probe_url = format!("{base_url}/probe");

        let client = reqwest::Client::new();
        let (resp, _rec) = send_with_oauth_retry_internal(
            &client,
            "openai",
            Some(&store_path),
            false,
            Some(&token_url),
            |r| client.get(&probe_url).bearer_auth(&r.access_token),
        )
        .await
        .unwrap();

        assert_eq!(resp.status(), reqwest::StatusCode::UNAUTHORIZED);
        assert_eq!(refresh_hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(api_hits.load(std::sync::atomic::Ordering::SeqCst), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_manual_callback_input_accepts_full_url_and_validates_state() {
        let code = parse_manual_callback_input(
            "http://localhost:1455/auth/callback?code=abc_123&state=st_ok",
            "st_ok",
        )
        .unwrap();
        assert_eq!(code, "abc_123");

        // Raw code fallback
        assert_eq!(
            parse_manual_callback_input("raw_code_xyz", "st_ok").unwrap(),
            "raw_code_xyz"
        );

        // State mismatch rejected
        let err = parse_manual_callback_input(
            "http://localhost:1455/auth/callback?code=abc_123&state=wrong",
            "st_ok",
        )
        .unwrap_err();
        assert!(err.to_string().contains("state mismatch"));

        // OAuth error parameter propagated
        let err = parse_manual_callback_input(
            "http://localhost:1455/auth/callback?error=access_denied&error_description=User+cancelled",
            "st_ok",
        )
        .unwrap_err();
        assert!(err.to_string().contains("User cancelled"));
    }

    #[tokio::test]
    async fn manual_oauth_completion_exchanges_code_and_cancels_loopback() {
        let dir = std::env::temp_dir().join(format!("mint_pauth_manual_{}", Uuid::new_v4()));
        let store_path = dir.join("provider-auth.json");

        let refresh_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let api_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let base_url = spawn_mock_oauth_server(refresh_hits, api_hits, false).await;
        let token_url = format!("{base_url}/token");

        let cfg = MintConfig::default();
        let start = begin_provider_oauth_session_internal(
            &cfg,
            "openai",
            false,
            Some(token_url),
            Some(store_path.clone()),
        )
        .await
        .unwrap();

        // Extract state from authorize_url
        let query = start.authorize_url.split_once('?').unwrap().1;
        let params = parse_query_params(query);
        let state = params.get("state").unwrap();

        assert!(matches!(
            poll_provider_oauth_session(&start.session_id).await,
            OAuthSessionPollResult::Pending { .. }
        ));

        let pasted = format!(
            "{}?code=manual_code_99&state={state}",
            start.redirect_uri
        );
        let rec = complete_provider_oauth_manual(&start.session_id, &pasted)
            .await
            .unwrap();
        assert_eq!(rec.access_token, "fresh_tok_1");
        assert_eq!(
            load_store_from(&store_path)
                .unwrap()
                .providers
                .get("openai")
                .unwrap()
                .access_token,
            "fresh_tok_1"
        );
        assert_eq!(
            poll_provider_oauth_session(&start.session_id).await,
            OAuthSessionPollResult::NotFound
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn disconnect_and_revoke_calls_google_revoke_and_removes_local_token() {
        let dir = std::env::temp_dir().join(format!("mint_pauth_revoke_{}", Uuid::new_v4()));
        let store_path = dir.join("provider-auth.json");
        save_token_to_store(
            &store_path,
            ProviderTokenRecord {
                provider: "gemini".into(),
                access_token: "gem_acc".into(),
                refresh_token: Some("gem_ref_to_revoke".into()),
                expires_at: Some(now_unix_secs() + 3600),
                account_id: None,
                email: Some("dev@example.com".into()),
                source: "mint_oauth".into(),
                client_id: Some("cid".into()),
                client_secret: None,
            },
        )
        .unwrap();

        let revoke_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits_clone = revoke_hits.clone();
        tokio::spawn(async move {
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = vec![0u8; 2048];
                let n = socket.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.contains("gem_ref_to_revoke") {
                    hits_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                let _ = socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                    .await;
            }
        });

        let client = reqwest::Client::new();
        let revoke_url = format!("http://{addr}/revoke");
        let res = disconnect_and_revoke_internal(&client, "gemini", &store_path, Some(&revoke_url))
            .await
            .unwrap();

        assert!(res.removed_local);
        assert!(res.revoked_remotely);
        assert_eq!(revoke_hits.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(load_store_from(&store_path).unwrap().providers.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
