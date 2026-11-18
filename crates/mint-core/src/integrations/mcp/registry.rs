use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::{McpError, McpServer};

pub(super) fn parse_env(values: Vec<String>) -> Result<BTreeMap<String, String>, McpError> {
    values
        .into_iter()
        .map(|value| {
            let (key, value) = value.split_once('=').ok_or(McpError::InvalidEnvironment)?;
            Ok((key.into(), value.into()))
        })
        .collect()
}

// ── Server registry ──────────────────────────────────────────────────────────
//
// A curated catalog of well-known MCP servers, authored once in
// `mcp-registry.json` at the repo root and read by every surface — the CLI
// (`mint mcp registry`), the TUI `/mcp` add flow, and the renderer's Add form
// (`import … from '../../../../mcp-registry.json'`). Purely a presets layer over
// the normal add path; nothing here is required to add a server.

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct McpRegistryArgInput {
    pub label: String,
    #[serde(default)]
    pub placeholder: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct McpRegistryEnvVar {
    pub key: String,
    pub label: String,
    /// A URL where the user can obtain this credential, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct McpRegistryEntry {
    /// Catalog id, and the default server name when added.
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub desc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Extra positional args the user supplies (a path, a connection string).
    /// Their values are appended to `args` in order.
    #[serde(default, rename = "argInputs")]
    pub arg_inputs: Vec<McpRegistryArgInput>,
    #[serde(default, rename = "requiredEnv")]
    pub required_env: Vec<McpRegistryEnvVar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
}

/// The catalog, parsed once from `mcp-registry.json` at the repo root. A parse
/// failure is a build-time authoring bug, so panic rather than ship an empty
/// list — same contract as `slash::catalog::SLASH_COMMANDS`.
static MCP_REGISTRY: LazyLock<Vec<McpRegistryEntry>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../mcp-registry.json"
    )))
    .expect("mcp-registry.json is valid JSON matching Vec<McpRegistryEntry>")
});

pub fn mcp_registry() -> &'static [McpRegistryEntry] {
    &MCP_REGISTRY
}

pub fn mcp_registry_entry(key: &str) -> Option<&'static McpRegistryEntry> {
    MCP_REGISTRY.iter().find(|e| e.key == key)
}

/// Build an [`McpServer`] from a registry entry: its base `args` plus
/// `extra_args` (the `arg_inputs` values, in order), the given `env`, and its
/// icon.
pub fn expand_registry_entry(
    entry: &McpRegistryEntry,
    extra_args: &[String],
    env: BTreeMap<String, String>,
) -> McpServer {
    let mut args = entry.args.clone();
    args.extend(extra_args.iter().cloned());
    McpServer {
        command: entry.command.clone(),
        args,
        env,
        icon: entry.icon.clone(),
        disabled: false,
        url: None,
        headers: None,
        transport: None,
        timeout_secs: None,
    }
}


