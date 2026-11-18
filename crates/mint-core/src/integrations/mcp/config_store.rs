use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{MintConfig, load_config, save_config};

use super::registry::parse_env;
use super::session::close_mcp_session;
use super::{McpError, McpServer};

pub fn configured_mcp_servers(
    config: &MintConfig,
) -> Result<BTreeMap<String, McpServer>, McpError> {
    let servers: BTreeMap<String, McpServer> = config
        .extra
        .get("mcpServers")
        .cloned()
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    if servers
        .values()
        .any(|s| s.timeout_secs.is_some_and(|t| !(1..=3600).contains(&t)))
    {
        return Err(McpError::InvalidTimeout);
    }
    Ok(servers)
}

pub fn set_mcp_timeout(name: &str, timeout_secs: u64) -> Result<bool, McpError> {
    let mut config = load_config()?;
    let changed = set_server_timeout_in(&mut config, name, timeout_secs)?;
    if changed {
        save_config(&config)?;
    }
    Ok(changed)
}

pub fn parse_mcp_timeout(value: &str) -> Result<u64, McpError> {
    value
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|v| (1..=3600).contains(v))
        .ok_or(McpError::InvalidTimeout)
}

pub fn set_server_timeout_in(
    config: &mut MintConfig,
    name: &str,
    timeout_secs: u64,
) -> Result<bool, McpError> {
    if !(1..=3600).contains(&timeout_secs) {
        return Err(McpError::InvalidTimeout);
    }
    let mut servers = configured_mcp_servers(config)?;
    let Some(server) = servers.get_mut(name) else {
        return Ok(false);
    };
    server.timeout_secs = Some(timeout_secs);
    write_servers(config, servers)?;
    Ok(true)
}

pub fn list_mcp_servers() -> Result<BTreeMap<String, McpServer>, McpError> {
    configured_mcp_servers(&load_config()?)
}

// ── Server-config mutation ────────────────────────────────────────────────────
//
// Two layers so every surface can share the logic without double-saving:
//   * `*_in(&mut MintConfig, …)` — pure, no persistence. Used by the shared
//     slash engine (`crate::slash`), which reports `ConfigChanged` and lets the
//     host `save_config`.
//   * the `pub fn foo(…)` wrappers below — `load_config → *_in → save_config`,
//     for the CLI (`mint mcp …`) and any caller that owns the whole round-trip.

/// Insert or replace a server entry in `config.extra["mcpServers"]` (no save).
pub fn upsert_server_in(
    config: &mut MintConfig,
    name: &str,
    server: McpServer,
) -> Result<(), McpError> {
    let mut servers = configured_mcp_servers(config)?;
    servers.insert(name.to_string(), server);
    write_servers(config, servers)
}

/// Remove a server entry (no save). Returns whether it existed.
pub fn remove_server_in(config: &mut MintConfig, name: &str) -> Result<bool, McpError> {
    let mut servers = configured_mcp_servers(config)?;
    let removed = servers.remove(name).is_some();
    write_servers(config, servers)?;
    Ok(removed)
}

/// Drop every configured server (no save).
pub fn clear_servers_in(config: &mut MintConfig) -> Result<(), McpError> {
    write_servers(config, BTreeMap::new())
}

/// Flip `mcpServers[name].disabled` (no save); kills a live session on disable.
/// Returns whether the server existed.
pub fn set_server_disabled_in(
    config: &mut MintConfig,
    name: &str,
    disabled: bool,
) -> Result<bool, McpError> {
    let mut servers = configured_mcp_servers(config)?;
    let Some(server) = servers.get_mut(name) else {
        return Ok(false);
    };
    server.disabled = disabled;
    write_servers(config, servers)?;
    if disabled {
        close_mcp_session(name);
    }
    Ok(true)
}

/// Partial edit of an existing server (no save); `None` fields are left as-is.
/// Returns whether the server existed.
pub fn update_server_in(
    config: &mut MintConfig,
    name: &str,
    command: Option<String>,
    args: Option<Vec<String>>,
    env: Option<BTreeMap<String, String>>,
    icon: Option<Option<String>>,
) -> Result<bool, McpError> {
    let mut servers = configured_mcp_servers(config)?;
    let Some(server) = servers.get_mut(name) else {
        return Ok(false);
    };
    if let Some(command) = command {
        server.command = command;
    }
    if let Some(args) = args {
        server.args = args;
    }
    if let Some(env) = env {
        server.env = env;
    }
    if let Some(icon) = icon {
        server.icon = icon;
    }
    write_servers(config, servers)?;
    Ok(true)
}

pub fn add_mcp_server(
    name: &str,
    command: &str,
    args: Vec<String>,
    env: Vec<String>,
) -> Result<(), McpError> {
    let mut config = load_config()?;
    upsert_server_in(
        &mut config,
        name,
        McpServer {
            command: command.into(),
            args,
            env: parse_env(env)?,
            icon: None,
            disabled: false,
            url: None,
            headers: None,
            transport: None,
            timeout_secs: None,
        },
    )?;
    Ok(save_config(&config)?)
}

pub fn add_remote_mcp_server(
    name: &str,
    url: &str,
    headers: Option<BTreeMap<String, String>>,
) -> Result<(), McpError> {
    let mut config = load_config()?;
    upsert_server_in(
        &mut config,
        name,
        McpServer {
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            icon: None,
            disabled: false,
            url: Some(url.to_string()),
            headers,
            transport: Some("sse".to_string()),
            timeout_secs: None,
        },
    )?;
    Ok(save_config(&config)?)
}

pub fn remove_mcp_server(name: &str) -> Result<bool, McpError> {
    let mut config = load_config()?;
    let removed = remove_server_in(&mut config, name)?;
    save_config(&config)?;
    Ok(removed)
}

pub fn clear_mcp_servers() -> Result<(), McpError> {
    let mut config = load_config()?;
    clear_servers_in(&mut config)?;
    Ok(save_config(&config)?)
}

/// `load_config → set_server_disabled_in → save_config`. Returns whether the
/// server existed (a no-op, no save, if not).
pub fn set_mcp_server_disabled(name: &str, disabled: bool) -> Result<bool, McpError> {
    let mut config = load_config()?;
    let existed = set_server_disabled_in(&mut config, name, disabled)?;
    if existed {
        save_config(&config)?;
    }
    Ok(existed)
}

/// `load_config → update_server_in → save_config`. `env` entries are `KEY=VALUE`
/// strings, parsed here. Returns whether the server existed.
pub fn update_mcp_server(
    name: &str,
    command: Option<String>,
    args: Option<Vec<String>>,
    env: Option<Vec<String>>,
    icon: Option<Option<String>>,
) -> Result<bool, McpError> {
    let mut config = load_config()?;
    let env = env.map(parse_env).transpose()?;
    let existed = update_server_in(&mut config, name, command, args, env, icon)?;
    if existed {
        save_config(&config)?;
    }
    Ok(existed)
}


pub fn is_mcp_tool_allowed(config: &MintConfig, server_name: &str, tool_name: &str) -> bool {
    mcp_tool_allowed(config, server_name, tool_name)
}

pub(super) fn mcp_tool_allowed(config: &MintConfig, server_name: &str, tool_name: &str) -> bool {
    config
        .extra
        .get("allowedMcpTools")
        .and_then(|value| value.as_object())
        .map(|servers| {
            servers
                .get("*")
                .is_some_and(|tools| tool_allowed(tools, tool_name))
                || servers
                    .get(server_name)
                    .is_some_and(|tools| tool_allowed(tools, tool_name))
        })
        .unwrap_or(false)
}

fn tool_allowed(tools: &Value, tool_name: &str) -> bool {
    tools
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str())
                .any(|value| value == "*" || value == tool_name)
        })
        .unwrap_or(false)
}


fn write_servers(
    config: &mut MintConfig,
    servers: BTreeMap<String, McpServer>,
) -> Result<(), McpError> {
    config
        .extra
        .insert("mcpServers".into(), serde_json::to_value(servers)?);
    Ok(())
}

// ── Tool allowlist (`allowedMcpTools`) ────────────────────────────────────────

/// Add `tool` (or `"*"`) to `config.extra["allowedMcpTools"][server]` (no save).
/// Returns `false` when it was already covered — an exact match, or a `"*"`
/// entry already present for that server. Ported from
/// `crates/mint-cli/src/mcp.rs::allow` / `slash::allow_mcp_tool`.
pub fn allow_tool_in(config: &mut MintConfig, server: &str, tool: &str) -> bool {
    let allowed = config
        .extra
        .entry("allowedMcpTools".into())
        .or_insert_with(|| json!({}));
    if !allowed.is_object() {
        *allowed = json!({});
    }
    let servers = allowed.as_object_mut().expect("normalized to object");
    let list = servers
        .entry(server.to_owned())
        .or_insert_with(|| json!([]));
    if !list.is_array() {
        *list = json!([]);
    }
    let arr = list.as_array_mut().expect("normalized to array");
    if arr
        .iter()
        .any(|t| t.as_str() == Some(tool) || t.as_str() == Some("*"))
    {
        return false;
    }
    arr.push(Value::String(tool.to_owned()));
    true
}

/// Remove `tool` from `config.extra["allowedMcpTools"][server]` (no save).
/// `tool == "*"` clears the server's list entirely. Returns whether anything
/// changed.
pub fn disallow_tool_in(config: &mut MintConfig, server: &str, tool: &str) -> bool {
    let Some(arr) = config
        .extra
        .get_mut("allowedMcpTools")
        .and_then(|v| v.as_object_mut())
        .and_then(|m| m.get_mut(server))
        .and_then(|v| v.as_array_mut())
    else {
        return false;
    };
    let before = arr.len();
    if tool == "*" {
        arr.clear();
    } else {
        arr.retain(|t| t.as_str() != Some(tool));
    }
    before != arr.len()
}

/// Read view of `allowedMcpTools`: `server -> [tool, …]` (may contain `"*"`).
pub fn mcp_tool_allowlist(config: &MintConfig) -> BTreeMap<String, Vec<String>> {
    config
        .extra
        .get("allowedMcpTools")
        .and_then(|v| v.as_object())
        .map(|m| {
            m.iter()
                .filter_map(|(server, tools)| {
                    let tools = tools
                        .as_array()?
                        .iter()
                        .filter_map(|t| t.as_str().map(str::to_owned))
                        .collect();
                    Some((server.clone(), tools))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `load_config → allow_tool_in → save_config`. Returns whether it was added.
pub fn allow_mcp_tool(server: &str, tool: &str) -> Result<bool, McpError> {
    let mut config = load_config()?;
    let added = allow_tool_in(&mut config, server, tool);
    if added {
        save_config(&config)?;
    }
    Ok(added)
}

/// `load_config → disallow_tool_in → save_config`. Returns whether it changed.
pub fn disallow_mcp_tool(server: &str, tool: &str) -> Result<bool, McpError> {
    let mut config = load_config()?;
    let removed = disallow_tool_in(&mut config, server, tool);
    if removed {
        save_config(&config)?;
    }
    Ok(removed)
}


