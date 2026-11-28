use std::path::Path;

use crate::MintConfig;

use super::catalog;
use super::render::{md_heading, md_list, md_table};
use super::{SlashChoice, SlashEffect, SlashRequest, SlashResponse, error, message};

pub(super) fn cmd_help(cli: bool) -> SlashResponse {
    let rows: Vec<Vec<String>> = catalog::SLASH_COMMANDS
        .iter()
        .filter(|c| {
            if cli {
                c.on_cli()
            } else {
                c.surfaces.iter().any(|s| s == "web" || s == "desktop")
            }
        })
        .map(|c| {
            vec![
                format!("`{}`", c.token),
                c.description.clone(),
                if c.usage.is_empty() {
                    String::new()
                } else {
                    format!("`{}`", c.usage)
                },
            ]
        })
        .collect();
    let mut md = md_heading("⚡ Slash Commands");
    md.push_str(&md_table(&["Command", "Description", "Usage"], &rows));
    message(md)
}

pub(super) fn parse_on_off(s: &str) -> Option<bool> {
    match s.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "enable" => Some(true),
        "off" | "false" | "disable" => Some(false),
        _ => None,
    }
}

pub(super) fn needs_on_off(command: &str, title: &str) -> SlashResponse {
    SlashResponse::NeedsChoice {
        command: command.to_string(),
        title: format!("{title} — on or off?"),
        options: vec![
            SlashChoice {
                label: "on".into(),
                value: "on".into(),
            },
            SlashChoice {
                label: "off".into(),
                value: "off".into(),
            },
        ],
    }
}

pub(super) fn cmd_plan(req: &SlashRequest, rest: &str) -> SlashResponse {
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        needs_on_off(
            "/plan",
            "Plan Mode (investigate read-only and present plan)",
        )
    } else if trimmed == "on" {
        SlashResponse::Applied {
            markdown: "📋 Plan Mode **ON** (agent will investigate read-only and present a plan before editing).".into(),
            effects: vec![SlashEffect::PlanModeChanged { enabled: true }],
        }
    } else if trimmed == "off" {
        SlashResponse::Applied {
            markdown: "📋 Plan Mode **OFF**.".into(),
            effects: vec![SlashEffect::PlanModeChanged { enabled: false }],
        }
    } else if trimmed == "list" || trimmed.starts_with("list ") {
        let list_arg = trimmed.trim_start_matches("list").trim();
        let ws = req.workspace();
        let plan_dir = ws.join(".agents").join("plans");
        if !list_arg.is_empty() {
            let arg = list_arg;
            let mut found_content = None;
            if let Ok(rd) = std::fs::read_dir(&plan_dir) {
                let mut files: Vec<_> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file())
                    .collect();
                files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
                if let Ok(idx) = arg.parse::<usize>() {
                    if let Some(path) = idx.checked_sub(1).and_then(|i| files.get(i)) {
                        if let Ok(content) = std::fs::read_to_string(path) {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or_default()
                                .to_string();
                            found_content = Some((name, content));
                        }
                    }
                } else {
                    for path in &files {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_string();
                        if name.contains(arg) {
                            if let Ok(content) = std::fs::read_to_string(path) {
                                found_content = Some((name, content));
                                break;
                            }
                        }
                    }
                }
            }
            match found_content {
                Some((name, content)) => message(format!("### Plan: {}\n\n{}", name, content)),
                None => error(format!(
                    "No saved plan matching \"{}\" under `.agents/plans/`",
                    arg
                )),
            }
        } else {
            let mut entries = Vec::new();
            if let Ok(rd) = std::fs::read_dir(&plan_dir) {
                let mut files: Vec<_> = rd
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file())
                    .collect();
                files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
                for (idx, path) in files.iter().enumerate() {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_string();
                    let first_line = std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|s| {
                            s.lines()
                                .find(|l| !l.trim().is_empty())
                                .map(|l| l.trim().trim_start_matches('#').trim().to_string())
                        })
                        .unwrap_or_default();
                    entries.push(format!("- **[{}] `{}`**: {}", idx + 1, name, first_line));
                }
            }
            if entries.is_empty() {
                message("No saved plans found under `.agents/plans/`.")
            } else {
                message(format!(
                    "### Saved Plans\n\n{}\n\n*Type `/plan list <number>` or `/plan show <name>` to view.*",
                    entries.join("\n")
                ))
            }
        }
    } else if let Some(show_arg) = trimmed.strip_prefix("show") {
        let arg = show_arg.trim();
        let ws = req.workspace();
        let plan_dir = ws.join(".agents").join("plans");
        let mut found_content = None;
        if let Ok(rd) = std::fs::read_dir(&plan_dir) {
            let mut files: Vec<_> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .collect();
            files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
            if let Ok(idx) = arg.parse::<usize>() {
                if let Some(path) = idx.checked_sub(1).and_then(|i| files.get(i)) {
                    if let Ok(content) = std::fs::read_to_string(path) {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or_default()
                            .to_string();
                        found_content = Some((name, content));
                    }
                }
            } else {
                for path in &files {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_string();
                    if name.contains(arg) {
                        if let Ok(content) = std::fs::read_to_string(path) {
                            found_content = Some((name, content));
                            break;
                        }
                    }
                }
            }
        }
        match found_content {
            Some((name, content)) => message(format!("### Plan: {}\n\n{}", name, content)),
            None => error(format!(
                "No saved plan matching \"{}\" under `.agents/plans/`",
                arg
            )),
        }
    } else {
        SlashResponse::ForwardToAgent {
            prompt: trimmed.to_string(),
            agent_mode: true,
            plan_mode: true,
        }
    }
}

pub(super) fn cmd_bool_toggle(
    rest: &str,
    command: &str,
    label: &str,
    current: bool,
    set: fn(&mut MintConfig, bool),
    config: &mut MintConfig,
) -> SlashResponse {
    match parse_on_off(rest) {
        None if rest.is_empty() => {
            let mut response = needs_on_off(command, label);
            if command == "/autoskill"
                && let SlashResponse::NeedsChoice { options, .. } = &mut response
            {
                options[usize::from(!current)].label.push_str(" (current)");
            }
            response
        }
        None => error(format!("Usage: {command} [on|off]")),
        Some(v) => {
            set(config, v);
            SlashResponse::Applied {
                markdown: format!(
                    "✅ {label} **{}**{}.",
                    if v { "ON" } else { "OFF" },
                    if v == current { " (unchanged)" } else { "" }
                ),
                effects: vec![SlashEffect::ConfigChanged],
            }
        }
    }
}

pub(super) fn cmd_workspace_history(
    req: &SlashRequest,
    undo: bool,
    config: &MintConfig,
) -> SlashResponse {
    let capability = if undo {
        crate::Capability::Write
    } else {
        crate::Capability::Read
    };
    let root = match crate::assert_path_capability(&req.workspace(), capability, config) {
        Ok(root) => root,
        Err(reason) => return error(reason),
    };
    if undo {
        match crate::system::workspace_history::undo(&root, None) {
            Ok(Some(entry)) => SlashResponse::Applied {
                markdown: format!("✅ {}", entry.label),
                effects: vec![SlashEffect::WorkspaceFilesChanged],
            },
            Ok(None) => message("There is no workspace action to undo."),
            Err(reason) => error(reason),
        }
    } else {
        match crate::system::workspace_history::list(&root) {
            Ok(entries) if entries.is_empty() => message(
                "No workspace file history yet. File edits are backed up before changes, including projects without Git.",
            ),
            Ok(entries) => message(format!(
                "Recent workspace file actions (newest first):\n\n{}\n\nUse `/undo` to undo the latest action. Changed files and occupied restore paths are protected.",
                entries
                    .iter()
                    .take(20)
                    .map(|entry| format!("- {}", entry.label.trim_start_matches("Undo ")))
                    .collect::<Vec<_>>()
                    .join("\n")
            )),
            Err(reason) => error(reason),
        }
    }
}

pub(super) fn cmd_rewind(req: &SlashRequest, rest: &str) -> SlashResponse {
    let chat_id = crate::CHAT_CLI_ID;
    let root = req.workspace();
    let checkpoints = crate::git::list_checkpoints(chat_id);

    if rest.trim().is_empty() {
        if checkpoints.is_empty() {
            return message(
                "No git checkpoints recorded yet.\n\nCheckpoints are created automatically before mutating file actions (`write_file`, `apply_patch`).",
            );
        }
        let mut md = String::from("### ↺ Available Git Checkpoints (Time Machine)\n\n");
        md.push_str("| Step | Commit | Action | Target File |\n");
        md.push_str("| --- | --- | --- | --- |\n");
        for cp in checkpoints.iter().rev() {
            let hash_short = if cp.commit_hash.len() >= 7 {
                &cp.commit_hash[..7]
            } else {
                &cp.commit_hash
            };
            let target = cp.target_path.as_deref().unwrap_or("-");
            md.push_str(&format!(
                "| **Step {}** | `{}` | `{}` | `{}` |\n",
                cp.step, hash_short, cp.action, target
            ));
        }
        md.push_str("\nUse `/rewind <step>` to restore your workspace to before that step, or `/rewind undo` to restore from the latest rescue snapshot.");
        message(md)
    } else if rest.trim().eq_ignore_ascii_case("undo") {
        match crate::git::undo_rollback(&root) {
            Ok(msg) => message(msg),
            Err(err) => error(format!("Failed to undo rewind: {err}")),
        }
    } else {
        match rest.trim().parse::<usize>() {
            Ok(step) => match crate::git::rollback_to_step(&root, chat_id, step) {
                Ok(msg) => message(msg),
                Err(err) => error(format!("Failed to rollback: {err}")),
            },
            Err(_) => error(format!(
                "Invalid step number: \"{rest}\". Usage: /rewind <step> or /rewind undo"
            )),
        }
    }
}

pub(super) fn cmd_cd(rest: &str) -> SlashResponse {
    if rest.is_empty() {
        return error("Usage: /cd <path>");
    }
    let dir = Path::new(rest);
    if !dir.is_dir() {
        return error(format!("Directory not found: {rest}"));
    }
    let path = dir
        .canonicalize()
        .unwrap_or_else(|_| dir.to_path_buf())
        .to_string_lossy()
        .into_owned();
    SlashResponse::Applied {
        markdown: format!("📁 Workspace: `{path}`"),
        effects: vec![SlashEffect::WorkspaceChanged { path }],
    }
}

pub(super) fn cmd_stats(config: &MintConfig, workspace: &Path) -> SlashResponse {
    let cron_count = crate::CronStore::open_default()
        .and_then(|s| s.list())
        .map(|j| j.len())
        .unwrap_or(0);
    let link_count = crate::list_linked_folders().map(|f| f.len()).unwrap_or(0);
    let fast = config
        .extra
        .get("fastMode")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut md = md_heading("📊 Session Stats");
    md.push_str(&md_list(&[
        format!("Provider: `{}`", config.ai_provider),
        format!("Model: `{}`", config.active_model()),
        format!("Workspace: `{}`", workspace.display()),
        format!("Fast mode: {}", if fast { "on" } else { "off" }),
        format!(
            "Multi-agent: {}",
            if config.enable_agent_collaboration {
                "on"
            } else {
                "off"
            }
        ),
        format!("Cron jobs: {cron_count}"),
        format!("Linked folders: {link_count}"),
    ]));
    message(md)
}
