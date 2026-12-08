use std::{
    collections::{BTreeMap, HashMap},
    io::Write,
    process::ChildStdin,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::{ConfigError, MintConfig};
use config_store::mcp_tool_allowed;
use session::{McpSessionBackend, get_or_start_session};

#[path = "../mcp_calls.rs"]
mod calls;
#[path = "../mcp_catalog.rs"]
pub mod catalog;
mod config_store;
#[path = "../mcp_device.rs"]
pub mod device;
mod registry;
mod session;
#[cfg(test)]
mod tests;

pub(crate) use calls::call_mcp_tool_reviewed;
pub use calls::{McpProgress, call_mcp_tool_async, cancel_mcp_calls};
pub use config_store::{
    add_mcp_server, add_remote_mcp_server, allow_mcp_tool, allow_tool_in, clear_mcp_servers,
    clear_servers_in, configured_mcp_servers, disallow_mcp_tool, disallow_tool_in,
    is_mcp_tool_allowed, list_mcp_servers, mcp_tool_allowlist, parse_mcp_timeout,
    remove_mcp_server, remove_server_in, set_mcp_server_disabled, set_mcp_timeout,
    set_server_disabled_in, set_server_timeout_in, update_mcp_server, update_server_in,
    upsert_server_in,
};
pub use registry::{
    McpRegistryArgInput, McpRegistryEntry, McpRegistryEnvVar, expand_registry_entry, mcp_registry,
    mcp_registry_entry,
};
pub(crate) use session::SessionBinding;
pub use session::{
    call_configured_mcp_tool, call_mcp_tool, close_all_mcp_sessions, close_mcp_session,
    drain_mcp_notifications, get_server_prompt, list_server_prompts, list_server_resources,
    list_server_tools, mcp_server_tool_names, read_server_resource, reauth_mcp_server,
    test_remote_mcp_connection,
};

const MCP_TIMEOUT: Duration = Duration::from_secs(30);

/// Extended per-request timeout used only while a session is mid-OAuth (its
/// reader threads saw an auth URL) — the user needs time to finish the browser
/// flow before the pending request gives up.
const MCP_OAUTH_TIMEOUT: Duration = Duration::from_secs(120);

/// Upper bound on un-drained server notifications a session buffers; the oldest
/// are dropped past this. Nothing drains `notifications` yet (see
/// `drain_mcp_notifications`), so this just caps memory on a long-lived session
/// talking to a chatty server.
const MAX_BUFFERED_NOTIFICATIONS: usize = 64;

pub(super) static MCP_ASYNC_RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .thread_name("mint-mcp-remote")
        .build()
        .expect("failed to start MCP async runtime")
});

fn block_on_mcp<F: std::future::Future<Output = T> + Send + 'static, T: Send + 'static>(f: F) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    MCP_ASYNC_RUNTIME.spawn(async move {
        let res = f.await;
        let _ = tx.send(res);
    });
    rx.recv().expect("MCP async task failed")
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct McpServer {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Set by the Desktop/Web MCP settings toggle to keep a server configured
    /// but temporarily off. A disabled server is hidden from the agent's server
    /// list and every `tools/*`, `resources/*`, and `prompts/*` call against it
    /// is refused before a process is spawned.
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headers: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(
        default,
        rename = "timeoutSecs",
        skip_serializing_if = "Option::is_none"
    )]
    pub timeout_secs: Option<u64>,
}

impl McpServer {
    pub fn is_remote(&self) -> bool {
        self.url
            .as_deref()
            .map(|u| !u.trim().is_empty())
            .unwrap_or(false)
    }

    pub fn remote_url(&self) -> Option<&str> {
        self.url.as_deref().filter(|u| !u.trim().is_empty())
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Error)]
pub enum McpError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("invalid MCP configuration: {0}")]
    InvalidConfig(#[from] serde_json::Error),
    #[error("MCP environment value must use KEY=VALUE format")]
    InvalidEnvironment,
    #[error("MCP server '{0}' is not configured")]
    MissingServer(String),
    #[error("MCP server '{0}' is disabled. Re-enable it in MCP Servers (or via /mcp) to use it.")]
    Disabled(String),
    #[error(
        "MCP tool '{server}/{tool}' is not allowed by policy. To allow it, please run: /mcp allow {server} {tool} (or /mcp allow {server} * to allow all tools on this server)"
    )]
    NotAllowed { server: String, tool: String },
    #[error("unable to start MCP server '{command}': {source}")]
    Start {
        command: String,
        source: std::io::Error,
    },
    #[error("remote MCP error: {0}")]
    Remote(String),
    #[error("MCP server stdin is unavailable")]
    MissingStdin,
    #[error("MCP server stdout is unavailable")]
    MissingStdout,
    #[error("unable to write MCP request: {0}")]
    Write(std::io::Error),
    #[error("MCP server response timed out")]
    Timeout,
    #[error("Stopped waiting for MCP; cancellation requested. Remote completion is unconfirmed")]
    Cancelled,
    #[error(
        "Stopped waiting for MCP; cancellation could not be delivered. Remote completion is unconfirmed"
    )]
    CancelledUndelivered,
    #[error(
        "MCP server response timed out; cancellation could not be delivered. Remote completion is unconfirmed"
    )]
    TimeoutUndelivered,
    #[error("invalid MCP timeout: expected 1–3600 seconds")]
    InvalidTimeout,
    #[error("MCP tool call failed: {0}")]
    Tool(Value),
    #[error("MCP preflight failed; no tool was executed: {0}")]
    Preflight(String),
}
