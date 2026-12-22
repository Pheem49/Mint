use std::path::Path;

use crate::MintConfig;

use super::render::{local_time, md_heading, md_list, md_table};
use super::{SlashEffect, SlashNavTarget, SlashResponse, error, message, split_sub};

pub(super) fn cmd_browser(rest: &str, config: &mut MintConfig) -> SlashResponse {
    let raw = rest.trim().to_ascii_lowercase();
    let custom_exe = config
        .extra
        .get("browserExecutable")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let exe_display = if !custom_exe.trim().is_empty() {
        custom_exe.trim()
    } else {
        "Auto-detect (Chrome / Chromium / Edge)"
    };

    if !raw.is_empty() && raw != "status" {
        return SlashResponse::Message {
            markdown: "Usage: `/browser` or `/browser status`.\n\n*Note: Agent tools `browser_*` have been superseded by headless Chrome shell execution and `mint browser run`.*".into(),
        };
    }

    SlashResponse::Message {
        markdown: format!(
            "### 🌐 Browser Automation Status\n\n\
             - **Engine**: Headless Chromium (CLI shell execution)\n\
             - **Executable**: `{}`\n\
             - **Interactive Runner**: `mint browser run --file <workflow.json>`\n\n\
             Browsing is executed via `google-chrome --headless=new` through `run_shell` or bounded headless workflows with `mint browser run`.",
            exe_display
        ),
    }
}

pub(super) fn cmd_memory(rest: &str) -> SlashResponse {
    let store = match crate::MemoryStore::open_default() {
        Ok(s) => s,
        Err(e) => return error(e),
    };
    let (sub, args) = split_sub(rest);
    match sub.as_str() {
        "get" if !args.is_empty() => match store.get_profile(args) {
            Ok(Some(value)) => message(format!("`{args}` = {value}")),
            Ok(None) => message(format!("`{args}` is not set.")),
            Err(e) => error(e),
        },
        "set" => {
            let (key, value) = split_sub(args);
            if key.is_empty() {
                return error("Usage: /memory set <key> <value>");
            }
            match store.set_profile(&key, value) {
                Ok(()) => message(format!("🧠 Stored `{key}`.")),
                Err(e) => error(e),
            }
        }
        "clear" => SlashResponse::Applied {
            markdown: "🧠 Cleared stored interactions for this conversation.".into(),
            effects: vec![SlashEffect::HistoryCleared],
        },
        "facts" => match store.list_facts(50) {
            Ok(facts) if facts.is_empty() => {
                message("🧠 No stored facts yet. Add one with `/remember <text>`.")
            }
            Ok(facts) => {
                let rows = facts
                    .iter()
                    .map(|f| vec![f.id.to_string(), fact_owner_label(f), f.body.clone()])
                    .collect::<Vec<_>>();
                message(md_table(&["id", "owner", "fact"], &rows))
            }
            Err(e) => error(e),
        },
        "forget" if !args.is_empty() => match store.forget_fact(args) {
            Ok(0) => message(format!("Nothing matched `{args}`.")),
            Ok(n) => message(format!("🧠 Forgot {n} fact(s).")),
            Err(e) => error(e),
        },
        "forget" => error("Usage: /memory forget <id-or-text>"),
        "promote" if !args.is_empty() => match args.parse::<i64>() {
            Ok(id) => match store.promote_fact(id) {
                Ok(true) => message(format!("🧠 Promoted fact {id} to shared memory.")),
                Ok(false) => message(format!(
                    "Fact {id} is not a subagent-scoped fact (nothing to promote)."
                )),
                Err(e) => error(e),
            },
            Err(_) => error("Usage: /memory promote <id>"),
        },
        "promote" => error("Usage: /memory promote <id>"),
        "" | "list" => message(
            "🧠 **Long-term memory** — `/remember <text>` to add a fact · `/memory facts` to list · `/memory forget <id>` · `/memory promote <id>` · `/memory get <key>` · `/memory set <key> <value>` · `/memory clear`.",
        ),
        _ => error(
            "Usage: /memory list | facts | forget <id> | promote <id> | clear | get <key> | set <key> <value>",
        ),
    }
}

/// Column shown by `/memory facts`: `via <subagent>` for a quarantined fact,
/// else `project` / `global` by scope.
fn fact_owner_label(fact: &crate::Fact) -> String {
    match &fact.agent_id {
        Some(name) => format!("via {name}"),
        None if fact.scope == "project" => "project".into(),
        None => "global".into(),
    }
}

pub(super) fn cmd_remember(rest: &str, workspace: &Path) -> SlashResponse {
    let (first, tail) = split_sub(rest);
    let (scope, project_path, body) = if first == "here" {
        (
            "project",
            Some(workspace.to_string_lossy().into_owned()),
            tail,
        )
    } else {
        ("user", None, rest.trim())
    };
    if body.is_empty() {
        return error("Usage: /remember [here] <text>");
    }
    let store = match crate::MemoryStore::open_default() {
        Ok(s) => s,
        Err(e) => return error(e),
    };
    match store.add_fact(scope, project_path.as_deref(), body, None, None) {
        Ok(Some(_)) => message(if scope == "project" {
            "🧠 Remembered (this project).".to_string()
        } else {
            "🧠 Remembered.".to_string()
        }),
        Ok(None) => message("🧠 Already remembered."),
        Err(e) => error(e),
    }
}

pub(super) fn cmd_cron(rest: &str, workspace: &Path) -> SlashResponse {
    let store = match crate::CronStore::open_default() {
        Ok(s) => s,
        Err(e) => return error(e),
    };
    let (sub, args) = split_sub(rest);
    match sub.as_str() {
        "" | "list" => match store.list() {
            Ok(jobs) if jobs.is_empty() => message(
                "⏰ No scheduled tasks. Add one with `/cron add <name> | <schedule> | <task>`.",
            ),
            Ok(jobs) => {
                let rows = jobs
                    .iter()
                    .map(|j| {
                        vec![
                            format!("`{}`", j.id),
                            j.name.clone(),
                            if j.enabled { "on".into() } else { "off".into() },
                            local_time(&j.next_run),
                        ]
                    })
                    .collect::<Vec<_>>();
                let mut md = md_heading("⏰ Scheduled Tasks");
                md.push_str(&md_table(&["ID", "Name", "State", "Next run"], &rows));
                message(md)
            }
            Err(e) => error(e),
        },
        "add" => {
            let fields: Vec<&str> = args.splitn(4, '|').map(str::trim).collect();
            let (name, schedule, task, tz) = match fields.as_slice() {
                [n, s, t] => (*n, *s, *t, None),
                [n, s, t, z] => (*n, *s, *t, Some(*z)),
                _ => return error("Usage: /cron add <name> | <schedule> | <task> | [timezone]"),
            };
            if name.is_empty() || task.is_empty() {
                return error("Usage: /cron add <name> | <schedule> | <task> | [timezone]");
            }
            let schedule = match tz {
                Some(tz) if !tz.is_empty() => {
                    match crate::localize_schedule(schedule, tz, chrono::Utc::now()) {
                        Ok(s) => s,
                        Err(e) => return error(e),
                    }
                }
                _ => schedule.to_string(),
            };
            match store.add(name, schedule, task, workspace.to_path_buf()) {
                Ok(job) => SlashResponse::Applied {
                    markdown: format!(
                        "⏰ Created cron job `{}` — next run: {}",
                        job.id,
                        local_time(&job.next_run)
                    ),
                    effects: vec![],
                },
                Err(e) => error(e),
            }
        }
        "edit" => {
            let fields: Vec<&str> = args.splitn(5, '|').map(str::trim).collect();
            let (id, name, schedule, task, ws) = match fields.as_slice() {
                [id, n, s, t] if !id.is_empty() && !n.is_empty() && !s.is_empty() && !t.is_empty() => {
                    (*id, *n, *s, *t, workspace.to_path_buf())
                }
                [id, n, s, t, w] if !id.is_empty() && !n.is_empty() && !s.is_empty() && !t.is_empty() => {
                    let p = if w.is_empty() {
                        workspace.to_path_buf()
                    } else {
                        Path::new(w).to_path_buf()
                    };
                    (*id, *n, *s, *t, p)
                }
                _ => {
                    return error(
                        "Usage: /cron edit <id> | <name> | <schedule> | <task> | [workspace]",
                    );
                }
            };
            match store.update(id, name.to_string(), schedule.to_string(), task.to_string(), ws) {
                Ok(Some(job)) => SlashResponse::Applied {
                    markdown: format!(
                        "⏰ Updated cron job `{}` — next run: {}",
                        job.id,
                        local_time(&job.next_run)
                    ),
                    effects: vec![],
                },
                Ok(None) => error(format!("No cron job with id `{id}`.")),
                Err(e) => error(e),
            }
        }
        "remove" | "rm" if !args.is_empty() => match store.remove(args) {
            Ok(true) => message(format!("🗑️ Removed `{args}`.")),
            Ok(false) => error(format!("No cron job with id `{args}`.")),
            Err(e) => error(e),
        },
        "enable" | "disable" if !args.is_empty() => {
            match store.set_enabled(args, sub == "enable") {
                Ok(Some(_)) => message(format!("✅ {sub}d `{args}`.")),
                Ok(None) => error(format!("No cron job with id `{args}`.")),
                Err(e) => error(e),
            }
        }
        _ => error(
            "Usage: /cron [list] | add <name> | <schedule> | <task> | [tz] | remove <id> | enable <id> | disable <id>",
        ),
    }
}

pub(super) fn cmd_link(rest: &str) -> SlashResponse {
    let (sub, args) = split_sub(rest);
    match sub.as_str() {
        "" | "list" => match crate::list_linked_folders() {
            Ok(folders) if folders.is_empty() => {
                message("🔗 No linked folders. Add one with `/link add <name> | <path> | <desc>`.")
            }
            Ok(folders) => {
                let items = folders
                    .values()
                    .map(|f| {
                        format!(
                            "**{}** — `{}`{}",
                            f.name,
                            f.path.display(),
                            f.description
                                .as_deref()
                                .filter(|d| !d.is_empty())
                                .map(|d| format!(" — {d}"))
                                .unwrap_or_default()
                        )
                    })
                    .collect::<Vec<_>>();
                let mut md = md_heading("🔗 Linked Folders");
                md.push_str(&md_list(&items));
                message(md)
            }
            Err(e) => error(e),
        },
        "add" => {
            let fields: Vec<&str> = args.splitn(3, '|').map(str::trim).collect();
            let (name, path, desc) = match fields.as_slice() {
                [n, p] => (*n, *p, None),
                [n, p, d] => (*n, *p, Some(d.to_string()).filter(|d| !d.is_empty())),
                _ => return error("Usage: /link add <name> | <path> | <description>"),
            };
            if name.is_empty() || path.is_empty() {
                return error("Usage: /link add <name> | <path> | <description>");
            }
            match crate::add_linked_folder(name, Path::new(path), desc) {
                Ok(()) => message(format!("🔗 Linked folder `{name}`.")),
                Err(e) => error(e),
            }
        }
        "describe" | "edit" => {
            let (name, desc) = match args.split_once('|') {
                Some((n, d)) => (n.trim(), Some(d.trim().to_string()).filter(|s| !s.is_empty())),
                None => (args.trim(), None),
            };
            if name.is_empty() {
                return error("Usage: /link describe <name> | <description>");
            }
            match crate::update_linked_folder_description(name, desc) {
                Ok(folder) => match folder.description {
                    Some(d) => message(format!("Updated description for `{name}`: {d}")),
                    None => message(format!("Cleared description for `{name}`.")),
                },
                Err(e) => error(e),
            }
        }
        "remove" | "rm" if !args.is_empty() => match crate::remove_linked_folder(args) {
            Ok(true) => message(format!("🗑️ Removed `{args}`.")),
            Ok(false) => error(format!("No linked folder named `{args}`.")),
            Err(e) => error(e),
        },
        "refresh" if !args.is_empty() => match crate::refresh_linked_folder(args) {
            Ok(status) => message(format!(
                "Indexed {} files in `{args}`.",
                status.indexed_files
            )),
            Err(e) => error(e),
        },
        "notes" if !args.is_empty() => match crate::list_linked_folder_notes(args) {
            Ok(notes) if notes.is_empty() => message(format!("No saved notes in `{args}`.")),
            Ok(notes) => message(md_list(
                &notes
                    .iter()
                    .map(|n| format!("`{}` — {} — {}", n.created_at, n.status, n.path))
                    .collect::<Vec<_>>(),
            )),
            Err(e) => error(e),
        },
        "save" => {
            let Some((name, content)) = args.split_once('|') else {
                return error("Usage: /link save <name> | <text>");
            };
            match crate::save_linked_folder_note(name.trim(), content.trim()) {
                Ok(note) if note.status == "saved" => {
                    message(format!("Saved note to `{}`: `{}`", name.trim(), note.path))
                }
                Ok(note) => error(note.error.unwrap_or_else(|| "note was not saved".into())),
                Err(e) => error(e),
            }
        }
        _ => error(
            "Usage: /link [list] | add <name> | <path> | <desc> | remove <name> | refresh <name> | notes <name> | save <name> | <text>",
        ),
    }
}

pub(super) fn cmd_subagent(rest: &str, workspace: &Path) -> SlashResponse {
    let (sub, _args) = split_sub(rest);
    match sub.as_str() {
        "" | "list" => {
            let subs = crate::list_subagents(Some(workspace));
            if subs.is_empty() {
                return message("🤖 No subagents configured.");
            }
            let items = subs
                .iter()
                .map(|s| {
                    let src = if s.builtin {
                        "built-in"
                    } else if s.source_path.contains(".agents/subagents") {
                        "workspace"
                    } else {
                        "global"
                    };
                    format!("**{}** _{}_ — {}", s.name, src, s.description)
                })
                .collect::<Vec<_>>();
            let mut md = md_heading("🤖 Subagents");
            md.push_str(&md_list(&items));
            message(md)
        }
        _ => SlashResponse::Navigate {
            target: SlashNavTarget::Skills,
            markdown: "Manage subagents in Settings.".into(),
        },
    }
}

/// Wrap a config mutation the host must persist.
fn applied(md: impl Into<String>) -> SlashResponse {
    SlashResponse::Applied {
        markdown: md.into(),
        effects: vec![SlashEffect::ConfigChanged],
    }
}

const MCP_USAGE: &str = "Usage: /mcp [list] | add <name> <cmd> [args…] | remove <name> | \
    enable|disable <name> | edit <name> command|args|icon <value> | \
    allow|disallow <server> <tool> | reauth <server> | clear";

pub(super) fn cmd_mcp(rest: &str, config: &mut MintConfig) -> SlashResponse {
    let (sub, args) = split_sub(rest);
    match sub.as_str() {
        "" | "list" => match crate::list_mcp_servers() {
            Ok(servers) if servers.is_empty() => {
                message("🔌 No MCP servers configured. Add one with `/mcp add`, or in Settings.")
            }
            Ok(servers) => {
                let items = servers
                    .iter()
                    .map(|(name, server)| {
                        if server.disabled {
                            format!("`{name}` _(disabled)_")
                        } else {
                            format!("`{name}`")
                        }
                    })
                    .collect::<Vec<_>>();
                let mut md = md_heading("🔌 MCP Servers");
                md.push_str(&md_list(&items));
                message(md)
            }
            Err(e) => error(e),
        },

        "add" => {
            // A trailing `--allow-all` anywhere in the tail opts every tool in.
            let mut tokens: Vec<&str> = args.split_whitespace().collect();
            let allow_all = tokens.iter().any(|t| *t == "--allow-all");
            tokens.retain(|t| *t != "--allow-all");
            let mut parts = tokens.into_iter();
            match (parts.next(), parts.next()) {
                (Some(name), Some(target)) => {
                    let is_url = target.starts_with("http://") || target.starts_with("https://");
                    let server = if is_url {
                        crate::McpServer {
                            command: String::new(),
                            args: Vec::new(),
                            env: Default::default(),
                            icon: None,
                            disabled: false,
                            url: Some(target.to_string()),
                            headers: None,
                            transport: Some("sse".to_string()),
                            timeout_secs: None,
                        }
                    } else {
                        crate::McpServer {
                            command: target.to_string(),
                            args: parts.map(str::to_string).collect(),
                            env: Default::default(),
                            icon: None,
                            disabled: false,
                            url: None,
                            headers: None,
                            transport: None,
                            timeout_secs: None,
                        }
                    };
                    match crate::upsert_server_in(config, name, server) {
                        Ok(()) => {
                            if allow_all {
                                crate::allow_tool_in(config, name, "*");
                            }
                            applied(format!(
                                "🔌 Added MCP server `{name}`{}.",
                                if allow_all {
                                    " (all tools allowed)"
                                } else {
                                    ""
                                }
                            ))
                        }
                        Err(e) => error(e),
                    }
                }
                _ => error("Usage: /mcp add <name> <command|url> [args…] [--allow-all]"),
            }
        }

        "remove" if !args.is_empty() => match crate::remove_server_in(config, args) {
            Ok(true) => applied(format!("🔌 Removed MCP server `{args}`.")),
            Ok(false) => error(format!("No MCP server named `{args}`.")),
            Err(e) => error(e),
        },

        "clear" => match crate::clear_servers_in(config) {
            Ok(()) => applied("🔌 Removed all MCP servers."),
            Err(e) => error(e),
        },

        "enable" | "disable" if !args.is_empty() => {
            let disable = sub == "disable";
            match crate::set_server_disabled_in(config, args, disable) {
                Ok(true) => applied(format!(
                    "🔌 {} `{args}`.",
                    if disable { "Disabled" } else { "Enabled" }
                )),
                Ok(false) => error(format!("No MCP server named `{args}`.")),
                Err(e) => error(e),
            }
        }

        "edit" => {
            let mut parts = args.splitn(3, char::is_whitespace);
            let (Some(name), Some(field)) = (parts.next(), parts.next()) else {
                return error("Usage: /mcp edit <name> command|args|icon|timeout <value>");
            };
            let value = parts.next().unwrap_or("").trim();
            if matches!(
                field.to_ascii_lowercase().as_str(),
                "timeout" | "timeoutsecs" | "timeout-secs"
            ) {
                return match crate::mcp::parse_mcp_timeout(value)
                    .and_then(|seconds| crate::mcp::set_server_timeout_in(config, name, seconds))
                {
                    Ok(true) => applied(format!("🔌 Updated `{name}` tool timeout.")),
                    Ok(false) => error(format!("No MCP server named `{name}`.")),
                    Err(e) => error(e),
                };
            }
            let edit = match field.to_ascii_lowercase().as_str() {
                "command" if !value.is_empty() => (Some(value.to_string()), None, None),
                "command" => return error("`/mcp edit <name> command <value>` needs a value"),
                "args" => (
                    None,
                    Some(value.split_whitespace().map(str::to_string).collect()),
                    None,
                ),
                "icon" => (
                    None,
                    None,
                    Some((!value.is_empty()).then(|| value.to_string())),
                ),
                _ => return error("Editable fields: command | args | icon | timeout"),
            };
            match crate::update_server_in(config, name, edit.0, edit.1, None, edit.2) {
                Ok(true) => applied(format!("🔌 Updated `{name}`.")),
                Ok(false) => error(format!("No MCP server named `{name}`.")),
                Err(e) => error(e),
            }
        }

        "allow" => {
            let mut parts = args.split_whitespace();
            match (parts.next(), parts.next()) {
                (Some(server), Some(tool)) => {
                    let added = crate::allow_tool_in(config, server, tool);
                    applied(if added {
                        format!("🔌 Allowed MCP tool `{server}/{tool}`.")
                    } else {
                        format!("🔌 `{server}/{tool}` was already allowed.")
                    })
                }
                _ => error("Usage: /mcp allow <server> <tool>"),
            }
        }

        "disallow" => {
            let mut parts = args.split_whitespace();
            match (parts.next(), parts.next()) {
                (Some(server), Some(tool)) => {
                    let removed = crate::disallow_tool_in(config, server, tool);
                    applied(if removed {
                        format!("🔌 Removed `{server}/{tool}` from the allowlist.")
                    } else {
                        format!("🔌 `{server}/{tool}` was not in the allowlist.")
                    })
                }
                _ => error("Usage: /mcp disallow <server> <tool>  (tool `*` clears the list)"),
            }
        }

        "reauth" if !args.is_empty() => match crate::reauth_mcp_server(args) {
            Ok(_) => message(format!("🔌 Re-ran OAuth for `{args}`.")),
            Err(e) => error(e),
        },

        "registry" | "catalog" => {
            let items: Vec<String> = crate::mcp_registry()
                .iter()
                .map(|e| {
                    let needs = if e.required_env.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " — needs `{}`",
                            e.required_env
                                .iter()
                                .map(|v| v.key.as_str())
                                .collect::<Vec<_>>()
                                .join("`, `")
                        )
                    };
                    format!("`{}` — {}{needs}", e.key, e.desc)
                })
                .collect();
            let mut md = md_heading("🔌 MCP server catalog");
            md.push_str(&md_list(&items));
            md.push_str(
                "\nAdd one from the Add MCP Server dialog, or `/mcp add <name> <cmd> [args…]`.",
            );
            message(md)
        }

        _ => error(MCP_USAGE),
    }
}
