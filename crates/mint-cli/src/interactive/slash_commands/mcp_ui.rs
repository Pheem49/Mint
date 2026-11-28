use super::*;

pub(super) fn handle_mcp_slash(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    subcmd: &str,
    args: &str,
) {
    match subcmd {
        "list" | "" => mcp_interactive_picker(session, ui),

        "add" => {
            let mut tokens: Vec<&str> = args.split_whitespace().collect();
            let allow_all = tokens.iter().any(|t| *t == "--allow-all");
            tokens.retain(|t| *t != "--allow-all");
            let mut parts = tokens.into_iter();
            match (parts.next(), parts.next()) {
                (Some(name), Some(target)) => {
                    let is_url = target.starts_with("http://") || target.starts_with("https://");
                    let result = if is_url {
                        crate::mcp::add_remote(name, target, None)
                    } else {
                        let arg_list: Vec<String> = parts.map(str::to_string).collect();
                        crate::mcp::add(name, target, arg_list, vec![])
                    };
                    match result {
                        Ok(()) => {
                            if allow_all {
                                let _ = crate::mcp::allow(name, "*");
                            }
                            ui.push_notice(format!(
                                "Added MCP server '{name}'{}.",
                                if allow_all {
                                    " (all tools allowed)"
                                } else {
                                    ""
                                }
                            ));
                            reload_session_config(session);
                        }
                        Err(e) => ui.push_notice(format!("MCP error: {e}")),
                    }
                }
                _ => ui.push_notice("/mcp add usage: <name> <command|url> [args...] [--allow-all]"),
            }
        }

        "remove" if !args.is_empty() => match crate::mcp::remove(args) {
            Ok(true) => {
                ui.push_notice(format!("Removed '{args}'."));
                reload_session_config(session);
            }
            Ok(false) => ui.push_notice(format!("No MCP server named '{args}'.")),
            Err(e) => ui.push_notice(format!("MCP error: {e}")),
        },

        "clear" => match crate::mcp::clear() {
            Ok(()) => {
                ui.push_notice("Removed all MCP servers.");
                reload_session_config(session);
            }
            Err(e) => ui.push_notice(format!("MCP error: {e}")),
        },

        "enable" | "disable" if !args.is_empty() => {
            let disable = subcmd == "disable";
            match crate::mcp::set_disabled(args, disable) {
                Ok(true) => {
                    ui.push_notice(format!(
                        "{} '{args}'.",
                        if disable { "Disabled" } else { "Enabled" }
                    ));
                    reload_session_config(session);
                }
                Ok(false) => ui.push_notice(format!("No MCP server named '{args}'.")),
                Err(e) => ui.push_notice(format!("MCP error: {e}")),
            }
        }

        "edit" => {
            let mut parts = args.splitn(3, char::is_whitespace);
            match (parts.next(), parts.next()) {
                (Some(name), Some(field)) => {
                    let value = parts.next().unwrap_or("").trim();
                    let result = match field.to_ascii_lowercase().as_str() {
                        "command" if !value.is_empty() => {
                            crate::mcp::edit(name, Some(value.to_string()), None, None, None)
                        }
                        "command" => {
                            ui.push_notice("/mcp edit <name> command <value> needs a value");
                            return;
                        }
                        "args" => crate::mcp::edit(
                            name,
                            None,
                            Some(value.split_whitespace().map(str::to_string).collect()),
                            None,
                            None,
                        ),
                        "icon" => crate::mcp::edit(
                            name,
                            None,
                            None,
                            None,
                            Some((!value.is_empty()).then(|| value.to_string())),
                        ),
                        "timeout" | "timeoutsecs" | "timeout-secs" => {
                            crate::mcp::set_timeout(name, value)
                        }
                        _ => {
                            ui.push_notice("Editable fields: command | args | icon | timeout");
                            return;
                        }
                    };
                    match result {
                        Ok(true) => {
                            ui.push_notice(format!("Updated '{name}'."));
                            reload_session_config(session);
                        }
                        Ok(false) => ui.push_notice(format!("No MCP server named '{name}'.")),
                        Err(e) => ui.push_notice(format!("MCP error: {e}")),
                    }
                }
                _ => ui.push_notice("/mcp edit usage: <name> command|args|icon|timeout <value>"),
            }
        }

        "allow" | "disallow" => {
            let mut parts = args.split_whitespace();
            match (parts.next(), parts.next()) {
                (Some(server), Some(tool)) => {
                    let (verb, result) = if subcmd == "allow" {
                        ("Allowed", crate::mcp::allow(server, tool))
                    } else {
                        ("Removed", crate::mcp::disallow(server, tool))
                    };
                    match result {
                        Ok(true) => {
                            ui.push_notice(format!("{verb} {server}/{tool}."));
                            reload_session_config(session);
                        }
                        Ok(false) => ui.push_notice(format!("No change for {server}/{tool}.")),
                        Err(e) => ui.push_notice(format!("MCP error: {e}")),
                    }
                }
                _ => ui.push_notice(format!("/mcp {subcmd} usage: <server> <tool>")),
            }
        }

        "reauth" if !args.is_empty() => {
            ui.push_notice(format!(
                "Re-authenticating MCP server '{args}'... (a browser tab may open)"
            ));
            match crate::mcp::reauth(args) {
                Ok(true) => ui.push_notice(format!("Re-authentication succeeded for '{args}'.")),
                Ok(false) => ui.push_notice(format!("Re-authentication failed for '{args}'.")),
                Err(e) => ui.push_notice(format!("MCP error: {e}")),
            }
        }

        _ => ui.push_notice(
            "/mcp usage: list | add <name> <cmd> [args...] | remove <name> | \
             enable|disable <name> | edit <name> command|args|icon <value> | \
             allow|disallow <server> <tool> | reauth <server> | clear",
        ),
    }
}

/// The `/mcp` flow: an "add" row plus every configured server; picking
/// a server opens a per-server action menu.
fn mcp_interactive_picker(session: &mut InteractiveSession, ui: &mut dyn CommandUi) {
    let servers = match crate::mcp::list() {
        Ok(servers) => servers,
        Err(e) => {
            ui.push_notice(format!("MCP error: {e}"));
            return;
        }
    };

    const ADD_ROW: &str = "＋ Add MCP server";
    const CANCEL: &str = "Cancel";

    let allowed = session
        .config
        .extra
        .get("allowedMcpTools")
        .and_then(|v| v.as_object())
        .cloned();

    let mut choices = vec![ChoiceItem::with_description(
        ADD_ROW,
        "Connect a new MCP server (catalog, remote SSE, or local stdio)",
        ADD_ROW,
    )];
    let mut names = Vec::new();
    for (name, srv) in &servers {
        let tools = allowed
            .as_ref()
            .and_then(|m| m.get(name))
            .and_then(|v| v.as_array());
        let label = match tools {
            Some(a) if a.iter().any(|t| t.as_str() == Some("*")) => "[tools: *]".to_string(),
            Some(a) if !a.is_empty() => format!(
                "[tools: {}]",
                a.iter()
                    .filter_map(|t| t.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            _ => "[no tools allowed]".to_string(),
        };
        let disabled = if srv.disabled { " (disabled)" } else { "" };
        let desc = if let Some(url) = srv.remote_url() {
            format!("(url: {url})")
        } else {
            format!("({} {})", srv.command, srv.args.join(" "))
        };
        choices.push(ChoiceItem::with_description(
            name.clone(),
            format!("{label}{disabled} {desc}"),
            name.clone(),
        ));
        names.push(name.clone());
    }
    choices.push(ChoiceItem::with_description(
        CANCEL,
        "Close this menu",
        CANCEL,
    ));

    let Ok(Some(idx)) = ui.prompt_choice(
        "MCP Servers",
        "Select a server to manage or add a new one",
        &choices,
    ) else {
        return;
    };
    let pick = &choices[idx].label;
    if pick == CANCEL {
        return;
    }
    if pick == ADD_ROW {
        mcp_add_flow(session, ui);
        return;
    }
    let name = names[idx - 1].clone();
    let disabled = servers.get(&name).map(|s| s.disabled).unwrap_or(false);
    mcp_server_actions(session, ui, &name, disabled);
}

fn mcp_add_flow(session: &mut InteractiveSession, ui: &mut dyn CommandUi) {
    let choices = vec![
        ChoiceItem::with_description(
            "From catalog",
            "Install from known MCP tools catalog",
            "catalog",
        ),
        ChoiceItem::with_description(
            "Remote URL (SSE)",
            "Connect to remote HTTP/SSE MCP endpoint",
            "remote",
        ),
        ChoiceItem::with_description(
            "Local Command (stdio)",
            "Run local command (e.g. npx, uvx)",
            "local",
        ),
    ];
    match ui.prompt_choice("Add MCP server", "Select server type", &choices) {
        Ok(Some(0)) => mcp_add_from_catalog(session, ui),
        Ok(Some(1)) => mcp_add_remote_flow(session, ui),
        Ok(Some(2)) => mcp_add_custom_flow(session, ui),
        _ => {}
    }
}

fn mcp_add_from_catalog(session: &mut InteractiveSession, ui: &mut dyn CommandUi) {
    let entries = crate::mcp::registry();
    let choices: Vec<ChoiceItem> = entries
        .iter()
        .map(|e| {
            let needs = if e.required_env.is_empty() {
                String::new()
            } else {
                " (needs a key)".to_string()
            };
            ChoiceItem::with_description(&e.name, format!("{}{needs}", e.desc), &e.key)
        })
        .collect();
    let Ok(Some(idx)) = ui.prompt_choice(
        "MCP server catalog",
        "Select an MCP server from catalog",
        &choices,
    ) else {
        return;
    };
    let entry = &entries[idx];

    // One prompt per declared argInput (path / connection string / …).
    let mut extra_args = Vec::new();
    for input in &entry.arg_inputs {
        let hint = if input.placeholder.is_empty() {
            input.label.clone()
        } else {
            format!("{} (e.g. {})", input.label, input.placeholder)
        };
        let value = ui
            .prompt_text(&entry.name, &hint, None)
            .ok()
            .flatten()
            .unwrap_or_default();
        let value = value.trim();
        if value.is_empty() {
            ui.push_notice(format!("Cancelled ('{}' is required).", input.label));
            return;
        }
        extra_args.push(value.to_string());
    }

    // One prompt per required env var.
    let mut env = Vec::new();
    for var in &entry.required_env {
        let prompt_body = if let Some(help) = &var.help {
            format!("{} (get one at {help})", var.label)
        } else {
            var.label.clone()
        };
        let value = ui
            .prompt_text(&entry.name, &prompt_body, None)
            .ok()
            .flatten()
            .unwrap_or_default();
        let value = value.trim();
        if value.is_empty() {
            ui.push_notice(format!("Cancelled ('{}' is required).", var.label));
            return;
        }
        env.push(format!("{}={value}", var.key));
    }

    let name = ui
        .prompt_text(
            "Server name",
            "Choose a unique name for this MCP server",
            Some(&entry.key),
        )
        .ok()
        .flatten()
        .unwrap_or_default();
    let name = if name.trim().is_empty() {
        entry.key.clone()
    } else {
        name.trim().to_string()
    };

    let allow_all = ui
        .prompt_confirm(
            "Allow the agent to call all of this server's tools now? (else approve them one by one)",
            false,
        )
        .unwrap_or(false);

    match crate::mcp::registry_add(&entry.key, Some(&name), extra_args, env, allow_all) {
        Ok(saved) => {
            ui.push_notice(format!(
                "Added MCP server '{saved}'{}.",
                if allow_all {
                    " (all tools allowed)"
                } else {
                    ""
                }
            ));
            reload_session_config(session);
        }
        Err(e) => ui.push_notice(format!("MCP error: {e}")),
    }
}

fn mcp_add_remote_flow(session: &mut InteractiveSession, ui: &mut dyn CommandUi) {
    let name = ui
        .prompt_text("Remote MCP Server", "Server name", None)
        .ok()
        .flatten()
        .unwrap_or_default();
    let name = name.trim().to_string();
    if name.is_empty() {
        ui.push_notice("Cancelled (no name).");
        return;
    }
    let url = ui
        .prompt_text(
            "Remote MCP Server",
            "Server URL (e.g. https://example.com/sse)",
            None,
        )
        .ok()
        .flatten()
        .unwrap_or_default();
    let url = url.trim().to_string();
    if url.is_empty() {
        ui.push_notice("Cancelled (no URL).");
        return;
    }
    let auth = ui
        .prompt_text(
            "Remote MCP Server",
            "Auth header or bearer token (blank for none, e.g. Bearer token)",
            None,
        )
        .ok()
        .flatten()
        .unwrap_or_default();
    let headers = if auth.trim().is_empty() {
        None
    } else {
        let mut map = std::collections::BTreeMap::new();
        let trimmed = auth.trim();
        if let Some((k, v)) = trimmed.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        } else if let Some((k, v)) = trimmed.split_once(':') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        } else if trimmed.starts_with("Bearer ") {
            map.insert("Authorization".to_string(), trimmed.to_string());
        } else {
            map.insert("Authorization".to_string(), format!("Bearer {trimmed}"));
        }
        Some(map)
    };

    match crate::mcp::add_remote(&name, &url, headers) {
        Ok(()) => {
            let allow_all = ui
                .prompt_confirm(
                    "Allow the agent to call all of this server's tools now? (else approve them one by one)",
                    false,
                )
                .unwrap_or(false);
            if allow_all {
                let _ = crate::mcp::allow(&name, "*");
            }
            ui.push_notice(format!(
                "Added Remote MCP server '{name}'{}.",
                if allow_all {
                    " (all tools allowed)"
                } else {
                    ""
                }
            ));
            reload_session_config(session);
        }
        Err(e) => ui.push_notice(format!("MCP error: {e}")),
    }
}

fn mcp_add_custom_flow(session: &mut InteractiveSession, ui: &mut dyn CommandUi) {
    let name = ui
        .prompt_text("Custom MCP Server", "Server name", None)
        .ok()
        .flatten()
        .unwrap_or_default();
    let name = name.trim().to_string();
    if name.is_empty() {
        ui.push_notice("Cancelled (no name).");
        return;
    }
    let command = ui
        .prompt_text(
            "Custom MCP Server",
            "Command or URL (e.g. npx or https://...)",
            None,
        )
        .ok()
        .flatten()
        .unwrap_or_default();
    let command = command.trim().to_string();
    if command.is_empty() {
        ui.push_notice("Cancelled (no command).");
        return;
    }

    if command.starts_with("http://") || command.starts_with("https://") {
        let auth = ui
            .prompt_text(
                "Remote MCP Server",
                "Auth header or bearer token (blank for none)",
                None,
            )
            .ok()
            .flatten()
            .unwrap_or_default();
        let headers = if auth.trim().is_empty() {
            None
        } else {
            let mut map = std::collections::BTreeMap::new();
            let trimmed = auth.trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                map.insert(k.trim().to_string(), v.trim().to_string());
            } else if let Some((k, v)) = trimmed.split_once(':') {
                map.insert(k.trim().to_string(), v.trim().to_string());
            } else if trimmed.starts_with("Bearer ") {
                map.insert("Authorization".to_string(), trimmed.to_string());
            } else {
                map.insert("Authorization".to_string(), format!("Bearer {trimmed}"));
            }
            Some(map)
        };
        match crate::mcp::add_remote(&name, &command, headers) {
            Ok(()) => {
                let allow_all = ui
                    .prompt_confirm(
                        "Allow the agent to call all of this server's tools now? (else approve them one by one)",
                        false,
                    )
                    .unwrap_or(false);
                if allow_all {
                    let _ = crate::mcp::allow(&name, "*");
                }
                ui.push_notice(format!(
                    "Added Remote MCP server '{name}'{}.",
                    if allow_all {
                        " (all tools allowed)"
                    } else {
                        ""
                    }
                ));
                reload_session_config(session);
            }
            Err(e) => ui.push_notice(format!("MCP error: {e}")),
        }
        return;
    }

    let args = ui
        .prompt_text(
            "Custom MCP Server",
            "Arguments (space-separated, blank for none)",
            None,
        )
        .ok()
        .flatten()
        .unwrap_or_default();
    let env_raw = ui
        .prompt_text(
            "Custom MCP Server",
            "Env vars (KEY=VALUE, comma-separated, blank for none)",
            None,
        )
        .ok()
        .flatten()
        .unwrap_or_default();

    let args: Vec<String> = args.split_whitespace().map(str::to_string).collect();
    let env: Vec<String> = env_raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    match crate::mcp::add(&name, &command, args, env) {
        Ok(()) => {
            let allow_all = ui
                .prompt_confirm(
                    "Allow the agent to call all of this server's tools now? (else approve them one by one)",
                    false,
                )
                .unwrap_or(false);
            if allow_all {
                let _ = crate::mcp::allow(&name, "*");
            }
            ui.push_notice(format!(
                "Added MCP server '{name}'{}.",
                if allow_all {
                    " (all tools allowed)"
                } else {
                    ""
                }
            ));
            reload_session_config(session);
        }
        Err(e) => ui.push_notice(format!("MCP error: {e}")),
    }
}

fn mcp_server_actions(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    name: &str,
    disabled: bool,
) {
    let toggle_label = if disabled {
        "Enable server"
    } else {
        "Disable server"
    };
    let actions = vec![
        ChoiceItem::with_description("Check connection", "Test tool discovery", "check"),
        ChoiceItem::with_description(
            "Allow all tools (*)",
            "Grant unrestricted tool call access",
            "allow_all",
        ),
        ChoiceItem::with_description(
            "Allow a specific tool",
            "Whitelist an individual tool name",
            "allow_tool",
        ),
        ChoiceItem::with_description(
            "Disallow a tool",
            "Remove a tool from allowlist",
            "disallow_tool",
        ),
        ChoiceItem::with_description(
            "Re-authenticate (OAuth)",
            "Trigger browser OAuth login flow",
            "reauth",
        ),
        ChoiceItem::with_description(toggle_label, "Toggle server active status", "toggle"),
        ChoiceItem::with_description(
            "Edit (command / args / icon)",
            "Update server settings",
            "edit",
        ),
        ChoiceItem::with_description("Remove server", "Delete server from config", "remove"),
        ChoiceItem::with_description("Back", "Return to MCP servers list", "back"),
    ];
    let Ok(Some(idx)) = ui.prompt_choice(&format!("MCP: {name}"), "Choose action", &actions) else {
        return;
    };

    match actions[idx].value.as_str() {
        "check" => match mint_core::list_server_tools(&session.config, name) {
            Ok(_) => ui.push_notice("● Connected"),
            Err(e) => ui.push_notice(format!("● Not connected: {e}")),
        },
        "allow_all" => match crate::mcp::allow(name, "*") {
            Ok(_) => {
                ui.push_notice(format!("Allowed all tools for '{name}'."));
                reload_session_config(session);
            }
            Err(e) => ui.push_notice(format!("MCP error: {e}")),
        },
        "allow_tool" => {
            let tool = ui
                .prompt_text(&format!("MCP: {name}"), "Tool name", None)
                .ok()
                .flatten()
                .unwrap_or_default();
            let tool = tool.trim();
            if tool.is_empty() {
                return;
            }
            match crate::mcp::allow(name, tool) {
                Ok(true) => {
                    ui.push_notice(format!("Allowed {name}/{tool}."));
                    reload_session_config(session);
                }
                Ok(false) => ui.push_notice(format!("{name}/{tool} was already allowed.")),
                Err(e) => ui.push_notice(format!("MCP error: {e}")),
            }
        }
        "disallow_tool" => {
            let tool = ui
                .prompt_text(
                    &format!("MCP: {name}"),
                    "Tool to remove (* to clear all)",
                    None,
                )
                .ok()
                .flatten()
                .unwrap_or_default();
            let tool = tool.trim();
            if tool.is_empty() {
                return;
            }
            match crate::mcp::disallow(name, tool) {
                Ok(true) => {
                    ui.push_notice(format!("Removed {name}/{tool} from the allowlist."));
                    reload_session_config(session);
                }
                Ok(false) => ui.push_notice(format!("{name}/{tool} was not in the allowlist.")),
                Err(e) => ui.push_notice(format!("MCP error: {e}")),
            }
        }
        "reauth" => {
            ui.push_notice(format!(
                "Re-authenticating '{name}'... (a browser tab may open)"
            ));
            match crate::mcp::reauth(name) {
                Ok(true) => ui.push_notice("Re-authentication succeeded."),
                Ok(false) => ui.push_notice("Re-authentication failed (see output above)."),
                Err(e) => ui.push_notice(format!("MCP error: {e}")),
            }
        }
        "toggle" => match crate::mcp::set_disabled(name, !disabled) {
            Ok(_) => {
                ui.push_notice(format!(
                    "{} '{name}'.",
                    if disabled { "Enabled" } else { "Disabled" }
                ));
                reload_session_config(session);
            }
            Err(e) => ui.push_notice(format!("MCP error: {e}")),
        },
        "edit" => mcp_edit_flow(session, ui, name),
        "remove" => {
            if ui
                .prompt_confirm(&format!("Remove MCP server '{name}'?"), false)
                .unwrap_or(false)
            {
                match crate::mcp::remove(name) {
                    Ok(_) => {
                        ui.push_notice(format!("Removed '{name}'."));
                        reload_session_config(session);
                    }
                    Err(e) => ui.push_notice(format!("MCP error: {e}")),
                }
            }
        }
        _ => {}
    }
}

pub(super) fn mcp_edit_flow(session: &mut InteractiveSession, ui: &mut dyn CommandUi, name: &str) {
    let Some(srv) = crate::mcp::list().ok().and_then(|m| m.get(name).cloned()) else {
        ui.push_notice(format!("No MCP server named '{name}'."));
        return;
    };
    let fields = vec![
        ChoiceItem::with_description("command", &srv.command, "command"),
        ChoiceItem::with_description("args", srv.args.join(" "), "args"),
        ChoiceItem::with_description("icon", srv.icon.as_deref().unwrap_or("(none)"), "icon"),
        ChoiceItem::with_description(
            "Tool timeout",
            format!("{} seconds", srv.timeout_secs.unwrap_or(300)),
            "timeout",
        ),
        ChoiceItem::with_description("Back", "Cancel edit", "back"),
    ];
    let Ok(Some(idx)) = ui.prompt_choice(&format!("Edit {name}"), "Select field to edit", &fields)
    else {
        return;
    };
    let result = match fields[idx].value.as_str() {
        "timeout" => {
            let current = srv.timeout_secs.unwrap_or(300).to_string();
            let Ok(Some(value)) = ui.prompt_text(
                &format!("Edit {name}"),
                "Tool timeout (seconds, 1–3600)",
                Some(&current),
            ) else {
                return;
            };
            crate::mcp::set_timeout(name, &value)
        }
        "command" => {
            let value = ui
                .prompt_text(&format!("Edit {name}"), "Command", Some(&srv.command))
                .ok()
                .flatten()
                .unwrap_or_default();
            let value = value.trim();
            if value.is_empty() {
                return;
            }
            crate::mcp::edit(name, Some(value.to_string()), None, None, None)
        }
        "args" => {
            let current = srv.args.join(" ");
            let value = ui
                .prompt_text(
                    &format!("Edit {name}"),
                    "Arguments (space-separated)",
                    Some(&current),
                )
                .ok()
                .flatten()
                .unwrap_or_default();
            crate::mcp::edit(
                name,
                None,
                Some(value.split_whitespace().map(str::to_string).collect()),
                None,
                None,
            )
        }
        "icon" => {
            let current = srv.icon.clone().unwrap_or_default();
            let value = ui
                .prompt_text(
                    &format!("Edit {name}"),
                    "Icon (blank to clear)",
                    Some(&current),
                )
                .ok()
                .flatten()
                .unwrap_or_default();
            let value = value.trim();
            crate::mcp::edit(
                name,
                None,
                None,
                None,
                Some((!value.is_empty()).then(|| value.to_string())),
            )
        }
        _ => return,
    };
    match result {
        Ok(_) => {
            ui.push_notice(format!("Updated '{name}'."));
            reload_session_config(session);
        }
        Err(e) => ui.push_notice(format!("MCP error: {e}")),
    }
}
