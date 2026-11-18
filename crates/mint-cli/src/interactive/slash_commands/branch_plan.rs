use super::*;

pub(super) fn parse_path_and_prompt(rest: &str) -> (String, String) {
    let rest = rest.trim();
    if rest.is_empty() {
        return (String::new(), String::new());
    }

    let mut chars = rest.chars();
    if let Some(first) = chars.next() {
        if first == '"' || first == '\'' {
            let quote = first;
            if let Some(end_idx) = rest[1..].find(quote) {
                let path = rest[1..1 + end_idx].to_string();
                let prompt = rest[1 + end_idx + 1..].trim().to_string();
                return (path, prompt);
            }
        }
    }

    if let Some((path, prompt)) = rest.split_once(char::is_whitespace) {
        (path.to_string(), prompt.trim().to_string())
    } else {
        (rest.to_string(), String::new())
    }
}
/// Newest-first list of saved plan files under `<root>/.agents/plans/`
/// (written by `agent::save_plan_file` when a plan is approved) — the
/// `YYYYMMDD-HHMMSS-slug.md` filename already sorts chronologically, so a
/// reverse lexicographic sort on the filename is enough.
pub(super) fn list_plan_files(root: &Path) -> Vec<PathBuf> {
    let plans_dir = root.join(".agents").join("plans");
    let Ok(entries) = std::fs::read_dir(&plans_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("md"))
        .collect();
    files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    files
}

/// First non-empty line of a file, truncated to 80 chars — same preview
/// style `/memory list` uses for its interaction previews.
pub(super) fn first_line_preview(path: &Path) -> String {
    let Ok(content) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let first = content
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let clean = first.trim_start_matches('#').trim();
    if clean.chars().count() > 80 {
        let short: String = clean.chars().take(80).collect();
        format!("{short}…")
    } else {
        clean.to_string()
    }
}

pub(super) fn format_plan_meta(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if stem.len() >= 15 && stem.as_bytes().get(8) == Some(&b'-') {
        let y = &stem[0..4];
        let m = &stem[4..6];
        let d = &stem[6..8];
        let hh = &stem[9..11];
        let mm = &stem[11..13];
        let ss = &stem[13..15];
        if y.chars().all(|c| c.is_ascii_digit())
            && m.chars().all(|c| c.is_ascii_digit())
            && d.chars().all(|c| c.is_ascii_digit())
            && hh.chars().all(|c| c.is_ascii_digit())
            && mm.chars().all(|c| c.is_ascii_digit())
            && ss.chars().all(|c| c.is_ascii_digit())
        {
            let date_str = format!("{y}-{m}-{d} {hh}:{mm}:{ss}");
            if stem.len() > 16 {
                let slug = &stem[16..];
                return format!("{date_str} · {slug}");
            } else {
                return date_str;
            }
        }
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string()
}


pub(super) fn handle_branch_slash(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    requested: &str,
) -> SlashResult {
    use mint_core::git::{BranchChange, BranchChangeOutcome, change_branch, read_branch_info};

    let info = match read_branch_info(&session.current_dir) {
        Ok(info) if info.is_repository => info,
        Ok(_) => {
            ui.push_notice("Current workspace is not a Git repository.");
            return SlashResult::Handled;
        }
        Err(error) => {
            ui.push_notice(format!("Git error: {error}"));
            return SlashResult::Handled;
        }
    };

    let (remote, branch) = if requested.is_empty() {
        let mut choices = info
            .branches
            .iter()
            .map(|branch| {
                (
                    format!(
                        "{branch}{}",
                        if info.current_branch.as_deref() == Some(branch) {
                            "  (current)"
                        } else {
                            ""
                        }
                    ),
                    false,
                    branch.clone(),
                )
            })
            .collect::<Vec<_>>();
        choices.extend(
            info.remote_branches
                .iter()
                .map(|branch| (format!("{branch}  (remote · track)"), true, branch.clone())),
        );
        if choices.is_empty() {
            ui.push_notice("No branches found in this workspace.");
            return SlashResult::Handled;
        }
        let items: Vec<ChoiceItem> = choices
            .iter()
            .map(|(label, is_remote, name)| {
                let desc = if *is_remote {
                    "remote · track"
                } else {
                    "local"
                };
                ChoiceItem::with_description(label.clone(), desc, name.clone())
            })
            .collect();
        match ui.prompt_choice("Switch Git Branch", "Select a branch to switch to", &items) {
            Ok(Some(idx)) => {
                let (_, is_remote, ref b) = choices[idx];
                (is_remote, b.clone())
            }
            _ => {
                ui.push_notice("Branch selection cancelled.");
                return SlashResult::Handled;
            }
        }
    } else if info.branches.iter().any(|branch| branch == requested) {
        (false, requested.to_string())
    } else if info
        .remote_branches
        .iter()
        .any(|branch| branch == requested)
    {
        (true, requested.to_string())
    } else {
        ui.push_notice(format!("Branch not found: {requested}"));
        return SlashResult::Handled;
    };

    if !remote && info.current_branch.as_deref() == Some(branch.as_str()) {
        ui.push_notice(format!("Already on branch {branch}."));
        return SlashResult::Handled;
    }

    let change = if remote {
        BranchChange::Track {
            remote_branch: branch.clone(),
        }
    } else {
        BranchChange::Switch {
            branch: branch.clone(),
        }
    };
    let result = match change_branch(&session.current_dir, &change, false) {
        Ok(BranchChangeOutcome::Changed { info }) => Ok(info),
        Ok(BranchChangeOutcome::ConfirmationRequired { .. }) => {
            match ui.prompt_confirm(
                "Workspace has uncommitted changes. Continue switching branches?",
                false,
            ) {
                Ok(true) => {
                    change_branch(&session.current_dir, &change, true).and_then(|outcome| {
                        match outcome {
                            BranchChangeOutcome::Changed { info } => Ok(info),
                            BranchChangeOutcome::ConfirmationRequired { .. } => {
                                Err("Workspace still requires confirmation.".to_string())
                            }
                        }
                    })
                }
                _ => {
                    ui.push_notice("Branch change cancelled.");
                    return SlashResult::Handled;
                }
            }
        }
        Err(error) => Err(error),
    };
    match result {
        Ok(next) => {
            let current = next.current_branch.as_deref().unwrap_or("detached HEAD");
            ui.push_notice(format!("Switched to {current}."));
        }
        Err(error) => ui.push_notice(format!("Git error: {error}")),
    }
    SlashResult::Handled
}

// ── /mcp interactive handling ────────────────────────────────────────────────

