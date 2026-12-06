const ANSI_BLUE: &str = crate::terminal_theme::ANSI_BLUE;

use super::*;

mod branch_plan;
mod companion;
mod handlers;
mod mcp_ui;
#[cfg(test)]
mod tests;

use branch_plan::{
    first_line_preview, format_plan_meta, handle_branch_slash, list_plan_files,
    parse_path_and_prompt,
};
use companion::{is_reachable, render_companion_status_panel};
use mcp_ui::handle_mcp_slash;
#[cfg(test)]
use mcp_ui::mcp_edit_flow;

async fn execute_core_slash(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    query: &str,
) -> Option<SlashResult> {
    use mint_core::slash::{SlashEffect, SlashRequest, SlashResponse};

    let trimmed = query.trim();
    let (cmd, _) = trimmed
        .split_once(char::is_whitespace)
        .map(|(c, r)| (c, r.trim()))
        .unwrap_or((trimmed, ""));

    let req = SlashRequest {
        input: trimmed.to_string(),
        cwd: Some(session.current_dir.to_string_lossy().to_string()),
        surface: Some("cli".to_string()),
        chat_id: Some(session.chat_id.clone()),
    };

    if matches!(
        cmd,
        "/models"
            | "/image-models"
            | "/image-provider"
            | "/video-models"
            | "/videomodels"
            | "/video-provider"
    ) {
        ui.set_status(vec!["Fetching available models…".into()]);
    }

    let response = mint_core::slash::execute_async(&req, &mut session.config).await;
    ui.clear_status();

    match response {
        SlashResponse::Message { markdown } => {
            if !markdown.is_empty() {
                if matches!(
                    cmd,
                    "/release-notes"
                        | "/release_notes"
                        | "/release-note"
                        | "/release_note"
                        | "/releasenotes"
                        | "/releasenote"
                ) {
                    ui.push_release_notes(&markdown);
                } else {
                    ui.push_command_output(markdown);
                }
            }
            Some(SlashResult::Handled)
        }
        SlashResponse::Applied { markdown, effects } => {
            let mut save_needed = false;
            for effect in &effects {
                match effect {
                    SlashEffect::ConfigChanged | SlashEffect::MultiAgentChanged { .. } => {
                        save_needed = true;
                    }
                    SlashEffect::ProviderChanged { display } => {
                        save_needed = true;
                        ui.push_notice(format!("Switched to: {display}"));
                    }
                    SlashEffect::FastModeChanged { enabled } => {
                        session.fast_mode = *enabled;
                        save_needed = true;
                    }
                    SlashEffect::PlanModeChanged { enabled } => {
                        session.plan_mode = *enabled;
                    }
                    SlashEffect::WorkspaceChanged { path } => {
                        let new_path = PathBuf::from(path);
                        if new_path.is_dir() {
                            session.current_dir = new_path;
                            let _ = std::env::set_current_dir(&session.current_dir);
                        }
                    }
                    SlashEffect::HistoryCleared => {
                        session.history.clear();
                        ui.clear_transcript();
                    }
                    SlashEffect::WorkspaceFilesChanged => {}
                    SlashEffect::ThinkingChanged { .. } => {
                        save_needed = true;
                    }
                }
            }
            if save_needed && !cfg!(test) {
                let _ = mint_core::save_config(&session.config);
            }
            if !markdown.is_empty() {
                ui.push_command_output(markdown);
            }
            Some(SlashResult::Handled)
        }
        SlashResponse::NeedsChoice {
            command,
            title,
            options,
        } => {
            let choice_items: Vec<ChoiceItem> = options
                .iter()
                .map(|opt| ChoiceItem::new(opt.label.clone(), opt.value.clone()))
                .collect();
            let (heading, body) = title.split_once('\n').unwrap_or((&title, ""));
            match ui.prompt_choice(heading, body, &choice_items) {
                Ok(Some(idx)) => {
                    let opt = &options[idx];
                    if opt.value == "__action:search" {
                        let text = ui
                            .prompt_text("Search models", "Search query", None)
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            let next_input = format!("{command} __action:search:{trimmed}");
                            return Box::pin(handle_slash_command(session, ui, &next_input)).await;
                        }
                        ui.push_notice("Cancelled.");
                        return Some(SlashResult::Handled);
                    }
                    if opt.value == "__action:custom" {
                        let custom = ui
                            .prompt_text("Custom model", "Enter custom model ID", None)
                            .ok()
                            .flatten()
                            .unwrap_or_default();
                        let trimmed = custom.trim();
                        if !trimmed.is_empty() {
                            let next_input = format!("{command} {trimmed}");
                            return Box::pin(handle_slash_command(session, ui, &next_input)).await;
                        }
                        ui.push_notice("Cancelled.");
                        return Some(SlashResult::Handled);
                    }
                    let next_input = format!("{command} {}", opt.value);
                    return Box::pin(handle_slash_command(session, ui, &next_input)).await;
                }
                Ok(None) => {
                    ui.push_notice("Command cancelled");
                }
                Err(e) => {
                    ui.report_error(&e);
                }
            }
            Some(SlashResult::Handled)
        }
        SlashResponse::ForwardToAgent {
            prompt, plan_mode, ..
        } => {
            if plan_mode {
                session.plan_mode = true;
            }
            Some(SlashResult::ForwardToAgent(prompt))
        }
        SlashResponse::Navigate { markdown, .. } => {
            if !markdown.is_empty() {
                ui.push_command_output(markdown);
            }
            Some(SlashResult::Handled)
        }
        SlashResponse::Exit => Some(SlashResult::Exit),
        SlashResponse::NotHandled => None,
    }
}

/// Route `/…` commands. Returns `None` if the input is not a slash command.
pub async fn handle_slash_command(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    query: &str,
) -> Option<SlashResult> {
    let trimmed = query.trim();
    if !trimmed.starts_with('/') {
        return None;
    }

    // Split into command word and optional rest
    let (cmd, rest) = trimmed
        .split_once(char::is_whitespace)
        .map(|(c, r)| (c, r.trim()))
        .unwrap_or((trimmed, ""));

    if cmd == "/mods" && rest == "run-tools" {
        let chat = mint_core::scoped_chat_id(
            &session.chat_id,
            Some(&session.current_dir.to_string_lossy()),
        );
        match mint_core::mods::pending_requests(&session.current_dir, &chat) {
            Ok(requests) => {
                for request in requests {
                    let body = format!(
                        "{} requests {}\n{}",
                        request["modId"],
                        request["action"],
                        serde_json::to_string_pretty(&request["input"]).unwrap_or_default()
                    );
                    if ui.prompt_confirm(&body, false).unwrap_or(false) {
                        let operation=serde_json::from_value(serde_json::json!({"workspacePath":session.current_dir,"chatId":chat,"action":"run_request","command":request["id"],"grantPermissions":true})).unwrap();
                        if let Err(error) = mint_core::mods::operate_async(operation).await {
                            ui.push_command_output(error);
                        }
                    }
                }
            }
            Err(error) => ui.push_command_output(error),
        }
        return Some(SlashResult::Handled);
    }

    // Check CLI-specific commands and interactive bare wizards first:
    let is_cli_only_or_wizard = matches!(
        cmd,
        "/plan"
            | "/thought"
            | "/think"
            | "/resume"
            | "/branch"
            | "/commit"
            | "/bg"
            | "/bg-task"
            | "/jobs"
            | "/tasks"
            | "/shells"
            | "/palette"
            | "/theme"
            | "/usage"
            | "/onboard"
            | "/image"
            | "/paste"
            | "/avatar"
            | "/n8n"
            | "/notebook"
            | "/exit"
            | "/quit"
    ) || (matches!(cmd, "/mcp" | "/cron" | "/subagent")
        && rest.is_empty())
        || (cmd == "/auth" && (rest.is_empty() || rest.eq_ignore_ascii_case("status")))
        || (cmd == "/models" && rest.split_whitespace().count() <= 1)
        || (cmd == "/memory"
            && (rest.is_empty()
                || rest.eq_ignore_ascii_case("list")
                || rest.eq_ignore_ascii_case("facts")
                || rest.eq_ignore_ascii_case("skills")))
        || (cmd == "/skill" && (rest.is_empty() || rest.eq_ignore_ascii_case("list")));

    if !is_cli_only_or_wizard {
        if let Some(res) = execute_core_slash(session, ui, trimmed).await {
            return Some(res);
        }
    }

    if let Some(res) = handlers::handle_legacy_slash_command(session, ui, cmd, rest).await {
        return Some(res);
    }

    if is_cli_only_or_wizard {
        if let Some(res) = execute_core_slash(session, ui, trimmed).await {
            return Some(res);
        }
    }

    None
}

/// Pull the just-persisted config back into the session so subsequent turns
/// (and the picker's own status labels) see the change.
fn reload_session_config(session: &mut InteractiveSession) {
    if let Ok(config) = mint_core::load_config() {
        session.config = config;
    }
}
