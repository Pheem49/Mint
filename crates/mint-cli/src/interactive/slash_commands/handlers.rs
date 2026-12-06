use super::*;

pub(super) async fn handle_legacy_slash_command(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    cmd: &str,
    rest: &str,
) -> Option<SlashResult> {
    match cmd {
        "/help" => {
            let mut lines = Vec::new();
            lines.push(format!(
                "{BLUE}────────────────────────────────────────────{RESET}"
            ));
            lines.push(format!("{MINT}  Mint Interactive Commands{RESET}"));
            lines.push(format!(
                "{BLUE}────────────────────────────────────────────{RESET}"
            ));
            for spec in SLASH_COMMANDS.iter() {
                let label = if spec.usage.is_empty() {
                    spec.token.to_string()
                } else {
                    format!("{} {}", spec.token, spec.usage)
                };
                lines.push(format!(
                    "  {MINT}{:<30}{RESET} {DIM}{}{RESET}",
                    label, spec.description
                ));
            }
            ui.push_command_output(lines.join("\n"));
            Some(SlashResult::Handled)
        }

        "/init" => Some(SlashResult::ForwardToAgent(
            mint_core::slash::INIT_AGENTS_MD_PROMPT.to_string(),
        )),

        "/edit" | "/retry" => {
            let scoped = mint_core::scoped_chat_id(
                &session.chat_id,
                Some(&session.current_dir.to_string_lossy()),
            );
            if let Ok(memory) = MemoryStore::open_default() {
                if let Ok(rows) = memory.interactions_for_chat(&scoped) {
                    if let Some(last) = rows.last() {
                        let turn_id = last.id;
                        let prompt_to_run = if rest.is_empty() {
                            last.user_text.clone()
                        } else {
                            rest.to_string()
                        };
                        let _ = memory.truncate_interactions_from(&scoped, turn_id);
                        ui.push_notice(format!(
                            "Truncated turn #{} from history. Resending with prompt:\n{}",
                            rows.len(),
                            prompt_to_run
                        ));
                        return Some(SlashResult::ForwardToAgent(prompt_to_run));
                    }
                }
            }
            ui.push_notice("No previous turn found to edit or retry.");
            Some(SlashResult::Handled)
        }

        "/fast" => {
            let choice = if rest.is_empty() {
                let options = vec![
                    ChoiceItem::new("on (hide thinking traces)", "on"),
                    ChoiceItem::new("off (show thinking traces)", "off"),
                ];
                match ui.prompt_choice("Select Fast Mode", "", &options) {
                    Ok(Some(0)) => Some(true),
                    Ok(Some(1)) => Some(false),
                    _ => None,
                }
            } else {
                match rest {
                    "on" => Some(true),
                    "off" => Some(false),
                    _ => {
                        ui.push_notice("/fast usage: /fast [on|off]");
                        None
                    }
                }
            };

            if let Some(mode) = choice {
                session.fast_mode = mode;
                if session.fast_mode {
                    ui.push_notice("[Fast] mode ON — thinking traces hidden");
                } else {
                    ui.push_notice("[Fast] mode OFF");
                }
            }
            Some(SlashResult::Handled)
        }

        "/resume" => {
            let target_session_id = if rest.is_empty() {
                prompt_resume_session_picker_with_ui(ui, &session.current_dir, &session.chat_id)
                    .ok()
                    .flatten()
            } else {
                let trimmed = rest.trim();
                let candidate =
                    if !trimmed.starts_with("cli::") && trimmed != mint_core::CHAT_CLI_ID {
                        format!("cli::{trimmed}")
                    } else {
                        trimmed.to_string()
                    };
                if let Ok(memory) = MemoryStore::open_default()
                    && let Ok(sessions) = memory.list_chat_sessions()
                    && sessions.iter().any(|s| s.id == candidate)
                {
                    Some(candidate)
                } else {
                    Some(trimmed.to_string())
                }
            };

            if let Some(target_id) = target_session_id {
                if target_id == session.chat_id {
                    ui.push_notice(format!("Already in session '{target_id}'."));
                } else {
                    session.chat_id = target_id.clone();
                    session.pending_image = None;
                    crate::companion_navigation::set_chat(&session.chat_id);
                    mint_core::live_sync::update_live_sync_chat_id(&session.chat_id);
                    ui.reload_transcript(&session.chat_id, &session.current_dir);
                    if let Ok(memory) = MemoryStore::open_default() {
                        let sessions = memory.list_chat_sessions().unwrap_or_default();
                        let title = sessions
                            .iter()
                            .find(|s| s.id == session.chat_id)
                            .map(|s| s.title.as_str())
                            .unwrap_or("Conversation");
                        ui.push_notice(format!("Switched to session: {title} ({target_id})"));
                        if let Ok(recent) = memory.get_session_preview(&session.chat_id, 2)
                            && let Some(last) = recent.first()
                        {
                            let snippet = crate::interactive::truncate_utf8(&last.user_text, 80);
                            ui.push_notice(format!("Last turn: {snippet}"));
                        }
                    } else {
                        ui.push_notice(format!("Switched to session: {target_id}"));
                    }
                }
            } else {
                ui.push_notice("Resume cancelled.");
            }
            Some(SlashResult::Handled)
        }

        "/rewind" => {
            let (target_rewind_chat_id, checkpoints) = {
                let local_cps = mint_core::git::list_checkpoints(&session.chat_id);
                if local_cps.is_empty() && session.chat_id != mint_core::CHAT_CLI_ID {
                    let fallback_cps = mint_core::git::list_checkpoints(mint_core::CHAT_CLI_ID);
                    if !fallback_cps.is_empty() {
                        (mint_core::CHAT_CLI_ID.to_string(), fallback_cps)
                    } else {
                        (session.chat_id.clone(), local_cps)
                    }
                } else {
                    (session.chat_id.clone(), local_cps)
                }
            };
            if rest.is_empty() {
                if checkpoints.is_empty() {
                    ui.push_notice(
                        "No git checkpoints recorded for this CLI session yet.\nCheckpoints are created automatically before mutating file actions (write_file, apply_patch).",
                    );
                } else {
                    let mut lines = vec![
                        format!("{BLUE}────────────────────────────────────────────{RESET}"),
                        format!("{MINT}  ↺ Available Git Checkpoints (Time Machine){RESET}"),
                        format!("{BLUE}────────────────────────────────────────────{RESET}"),
                    ];
                    for cp in checkpoints.iter().rev() {
                        let hash_short = if cp.commit_hash.len() >= 7 {
                            &cp.commit_hash[..7]
                        } else {
                            &cp.commit_hash
                        };
                        let target = cp.target_path.as_deref().unwrap_or("-");
                        lines.push(format!(
                            "  {MINT}Step {:<3}{RESET} {DIM}[{}]{RESET} {:<20} {DIM}({}){RESET}",
                            cp.step, hash_short, cp.action, target
                        ));
                    }
                    lines.push(format!(
                        "\n{DIM}Use {RESET}{MINT}/rewind <step>{RESET}{DIM} to restore workspace to before that step, or {RESET}{MINT}/rewind undo{RESET}{DIM} to recover from rescue snapshot.{RESET}"
                    ));
                    ui.push_command_output(lines.join("\n"));
                }
                Some(SlashResult::Handled)
            } else if rest.trim().eq_ignore_ascii_case("undo") {
                match mint_core::git::undo_rollback(&session.current_dir) {
                    Ok(msg) => ui.push_notice(msg),
                    Err(err) => ui.push_notice(format!("Failed to undo rewind: {err}")),
                }
                Some(SlashResult::Handled)
            } else {
                match rest.trim().parse::<usize>() {
                    Ok(step) => {
                        match mint_core::git::rollback_to_step(
                            &session.current_dir,
                            &target_rewind_chat_id,
                            step,
                        ) {
                            Ok(msg) => ui.push_notice(msg),
                            Err(err) => ui.push_notice(format!("Failed to rollback: {err}")),
                        }
                    }
                    Err(_) => {
                        ui.push_notice(format!(
                            "Invalid step number: \"{rest}\". Usage: /rewind <step> or /rewind undo"
                        ));
                    }
                }
                Some(SlashResult::Handled)
            }
        }

        "/auth" if rest.is_empty() || rest.eq_ignore_ascii_case("status") => {
            match ui.show_auth_popup(&mut session.config) {
                Ok(true) => Some(SlashResult::Handled),
                Ok(false) => None, // Classic CLI fallback to markdown table
                Err(error) => {
                    ui.report_error(&error);
                    Some(SlashResult::Handled)
                }
            }
        }

        "/usage" => {
            let trimmed = rest.trim();
            let lower = trimmed.to_ascii_lowercase();
            let (tab, days, force_refresh) = if lower.starts_with("stats") {
                let arg = lower.split_whitespace().nth(1).unwrap_or("30d");
                let d = match arg {
                    "7" | "7d" => 7,
                    "90" | "90d" => 90,
                    "all" | "0" => 0,
                    _ => 30,
                };
                (super::super::chat_tui::UsagePopupTab::Analytics, d, false)
            } else {
                let force = lower == "refresh" || lower == "--refresh";
                (super::super::chat_tui::UsagePopupTab::Quota, 30, force)
            };
            match ui.show_usage_popup(&session.config, tab, days, force_refresh) {
                Ok(true) => Some(SlashResult::Handled),
                Ok(false) => None, // Classic CLI fallback to shared markdown output
                Err(error) => {
                    ui.report_error(&error);
                    Some(SlashResult::Handled)
                }
            }
        }

        "/theme" => {
            let current = crate::terminal_theme::TuiTheme::from_config(&session.config.tui_theme);
            match ui.prompt_theme(current.index()) {
                Ok(Some(index)) => {
                    let selected = crate::terminal_theme::TuiTheme::from_index(index);
                    let previous = std::mem::replace(
                        &mut session.config.tui_theme,
                        selected.config_value().to_owned(),
                    );
                    if let Err(error) = mint_core::save_config(&session.config) {
                        session.config.tui_theme = previous;
                        ui.report_error(&error.into());
                    } else {
                        ui.set_theme(selected);
                        ui.push_notice(format!("Theme: {}", selected.label()));
                    }
                }
                Ok(None) => {}
                Err(error) => ui.report_error(&error),
            }
            Some(SlashResult::Handled)
        }

        "/onboard" => {
            match ui.prompt_onboard(&mut session.config) {
                Ok(true) => {
                    ui.push_notice("✔ Configuration updated successfully.");
                }
                Ok(false) => {
                    ui.push_notice("Onboarding cancelled.");
                }
                Err(error) => ui.report_error(&error),
            }
            Some(SlashResult::Handled)
        }

        "/palette" => {
            let options = vec![
                ChoiceItem::with_description(
                    "Quick Actions Menu",
                    "Show general quick actions",
                    "tip",
                ),
                ChoiceItem::with_description(
                    "Switch AI Model (/models)",
                    "Change active model or provider",
                    "/models",
                ),
                ChoiceItem::with_description(
                    "Toggle Plan Mode (/plan)",
                    "Turn plan mode on or off",
                    "/plan",
                ),
                ChoiceItem::with_description(
                    "Toggle Fast Mode (/fast)",
                    "Turn fast mode on or off",
                    "/fast",
                ),
                ChoiceItem::with_description(
                    "Git Checkpoint Rollback (/rewind)",
                    "Undo recent AI edits",
                    "/rewind",
                ),
                ChoiceItem::with_description(
                    "Manage MCP Servers (/mcp)",
                    "Add, remove, or configure tools",
                    "/mcp",
                ),
                ChoiceItem::with_description(
                    "Manage Memory & Facts (/memory)",
                    "View or clear project memory",
                    "/memory",
                ),
                ChoiceItem::with_description(
                    "Change Directory (/cd)",
                    "Change workspace directory",
                    "/cd",
                ),
                ChoiceItem::with_description(
                    "Clear Conversation (/clear)",
                    "Clear current conversation history",
                    "/clear",
                ),
                ChoiceItem::with_description(
                    "Help & Documentation (/help)",
                    "List all available slash commands",
                    "/help",
                ),
            ];
            match ui.prompt_choice(
                "Universal Command Palette",
                "Select command to run",
                &options,
            ) {
                Ok(Some(idx)) => {
                    let val = &options[idx].value;
                    if val == "tip" {
                        ui.push_notice(
                            "Tip: Type /<command> or press Tab to autocomplete commands anytime.",
                        );
                        Some(SlashResult::Handled)
                    } else {
                        Box::pin(handle_slash_command(session, ui, val)).await
                    }
                }
                _ => Some(SlashResult::Handled),
            }
        }

        "/thought" | "/think" => {
            if let Err(err) = ui.open_thought_viewer() {
                ui.push_notice(format!("Could not open thought viewer: {err}"));
            }
            Some(SlashResult::Handled)
        }

        "/plan" if rest == "list" || rest.starts_with("list ") => {
            let arg = rest.trim_start_matches("list").trim();
            let files = list_plan_files(&session.current_dir);
            if files.is_empty() {
                ui.push_notice("No saved plans yet under .agents/plans/");
            } else if !arg.is_empty() {
                let found = if let Ok(idx) = arg.parse::<usize>() {
                    idx.checked_sub(1).and_then(|i| files.get(i))
                } else {
                    files.iter().find(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.contains(arg))
                    })
                };
                match found {
                    Some(path) => match std::fs::read_to_string(path) {
                        Ok(content) => ui.push_plan(&content),
                        Err(e) => ui.push_notice(format!("Could not read plan file: {e}")),
                    },
                    None => ui.push_notice(format!(
                        "No saved plan matching \"{arg}\" — run /plan list to see saved plans."
                    )),
                }
            } else {
                let options = files
                    .iter()
                    .enumerate()
                    .map(|(idx, path)| {
                        let preview = first_line_preview(path);
                        let display_title = if preview.is_empty() {
                            path.file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("Untitled Plan")
                        } else {
                            &preview
                        };
                        let meta = format_plan_meta(path);
                        ChoiceItem::with_description(
                            format!("[{}] {}", idx + 1, display_title),
                            meta,
                            path.to_string_lossy().to_string(),
                        )
                    })
                    .collect::<Vec<_>>();

                match ui.prompt_choice(
                    "Select Saved Plan",
                    "Choose a plan to view its content (Press Enter to view, Esc to cancel)",
                    &options,
                ) {
                    Ok(Some(idx)) => {
                        if let Some(path) = files.get(idx) {
                            match std::fs::read_to_string(path) {
                                Ok(content) => {
                                    ui.push_plan(&content);
                                }
                                Err(e) => ui.push_notice(format!("Could not read plan file: {e}")),
                            }
                        }
                    }
                    _ => {}
                }
            }
            Some(SlashResult::Handled)
        }

        "/plan" if rest.starts_with("show") => {
            let arg = rest.trim_start_matches("show").trim();
            let files = list_plan_files(&session.current_dir);
            let found = if let Ok(idx) = arg.parse::<usize>() {
                idx.checked_sub(1).and_then(|i| files.get(i))
            } else {
                files.iter().find(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.contains(arg))
                })
            };
            match found {
                Some(path) => match std::fs::read_to_string(path) {
                    Ok(content) => ui.push_plan(&content),
                    Err(e) => ui.push_notice(format!("Could not read plan file: {e}")),
                },
                None => ui.push_notice(format!(
                    "No saved plan matching \"{arg}\" — run /plan list to see saved plans."
                )),
            }
            Some(SlashResult::Handled)
        }

        "/plan" => {
            let choice = if rest.is_empty() {
                let options = vec![
                    ChoiceItem::new("on (read-only until plan is approved)", "on"),
                    ChoiceItem::new("off (edits/shell run immediately)", "off"),
                ];
                match ui.prompt_choice("Select Plan Mode", "", &options) {
                    Ok(Some(0)) => Some(true),
                    Ok(Some(1)) => Some(false),
                    _ => None,
                }
            } else {
                match rest {
                    "on" => Some(true),
                    "off" => Some(false),
                    task => {
                        session.plan_mode = true;
                        ui.push_notice("[Plan] mode ON — agent will investigate read-only and present a plan before editing");
                        return Some(SlashResult::ForwardToAgent(task.to_string()));
                    }
                }
            };

            if let Some(mode) = choice {
                session.plan_mode = mode;
                if session.plan_mode {
                    ui.push_notice("[Plan] mode ON — agent will investigate read-only and present a plan via exit_plan_mode before editing files or running commands");
                } else {
                    ui.push_notice("[Plan] mode OFF");
                }
            }
            Some(SlashResult::Handled)
        }

        "/models" => {
            if rest.split_whitespace().count() <= 1 {
                let initial_provider = if rest.trim().is_empty() {
                    None
                } else {
                    Some(rest.trim())
                };
                match ui.show_models_popup(&mut session.config, initial_provider) {
                    Ok(Some(Some(display_name))) => {
                        ui.push_notice(format!("Active model: {display_name}"));
                        return Some(SlashResult::Handled);
                    }
                    Ok(Some(None)) => {
                        return Some(SlashResult::Handled);
                    }
                    Ok(None) => {} // Classic CLI fallback below
                    Err(error) => {
                        ui.report_error(&error);
                        return Some(SlashResult::Handled);
                    }
                }
            }

            let selected_provider = if rest.is_empty() {
                let providers = session.config.available_providers();
                let choices: Vec<ChoiceItem> = providers
                    .iter()
                    .map(|p| ChoiceItem::new(p.clone(), p.clone()))
                    .collect();
                match ui.prompt_choice("Select AI provider", "", &choices) {
                    Ok(Some(idx)) => providers.get(idx).cloned(),
                    Ok(None) => {
                        ui.push_notice("Cancelled provider selection.");
                        None
                    }
                    Err(e) => {
                        ui.push_notice(format!("Error selecting provider: {e}"));
                        None
                    }
                }
            } else {
                Some(rest.to_owned())
            };

            if let Some(provider) = selected_provider {
                match session.config.set_active_model(&provider, None) {
                    Ok(mut display_name) => {
                        ui.set_status(vec![format!("Fetching available models for {provider}...")]);
                        let mut model_options =
                            mint_core::slash::models::model_options_for_provider_async(
                                &session.config,
                                &provider,
                            )
                            .await;
                        ui.clear_status();
                        let current_model = session.config.active_model().to_string();
                        if !current_model.is_empty()
                            && !model_options.iter().any(|m| m == &current_model)
                        {
                            model_options.insert(0, current_model.clone());
                        }

                        if !model_options.is_empty() {
                            let choices: Vec<ChoiceItem> = model_options
                                .iter()
                                .map(|m| ChoiceItem::new(m.clone(), m.clone()))
                                .collect();
                            match ui.prompt_choice(
                                &format!("Select {provider} model"),
                                "",
                                &choices,
                            ) {
                                Ok(Some(idx)) => {
                                    if let Some(model) = model_options.get(idx)
                                        && model != &current_model
                                    {
                                        match session
                                            .config
                                            .set_active_model(&provider, Some(model))
                                        {
                                            Ok(name) => display_name = name,
                                            Err(error) => {
                                                ui.push_notice(format!("Config error: {error}"));
                                            }
                                        }
                                    }
                                }
                                Ok(None) => {}
                                Err(e) => {
                                    ui.push_notice(format!("Error selecting model: {e}"));
                                }
                            }
                        }

                        ui.push_notice(format!("Active model: {display_name}"));
                    }
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            }
            Some(SlashResult::Handled)
        }

        "/multi-agent" => {
            if rest == "on" || rest == "off" {
                session.config.enable_agent_collaboration = rest == "on";
                match mint_core::save_config(&session.config) {
                    Ok(()) => ui.push_notice(format!(
                        "Multi-Agent collaboration set to: {}",
                        if session.config.enable_agent_collaboration {
                            "Enabled"
                        } else {
                            "Disabled"
                        }
                    )),
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            } else if !rest.is_empty() {
                ui.push_notice("Usage: /multi-agent [on|off]");
            } else {
                let collab_status = if session.config.enable_agent_collaboration {
                    format!("{MINT}Enabled (on){RESET}")
                } else {
                    format!("{DIM}Disabled (off){RESET}")
                };
                let mut lines = vec![
                    format!("{BLUE}Multi-Agent System Settings:{RESET}"),
                    format!("  Global Collaboration: {collab_status}"),
                    format!("\n{BLUE}Configured Agents:{RESET}"),
                ];
                if session.config.agents.is_empty() {
                    lines.push("  No agents configured.".to_string());
                } else {
                    for agent in &session.config.agents {
                        let status_label = if agent.enabled {
                            format!("{MINT}[Enabled]{RESET}")
                        } else {
                            format!("{DIM}[Disabled]{RESET}")
                        };
                        lines.push(format!(
                            "  {:<15} {}  Provider: {:<12} Model: {}",
                            agent.name, status_label, agent.provider, agent.model
                        ));
                        let truncated_instruction = if agent.system_instruction.chars().count() > 60
                        {
                            let head: String = agent.system_instruction.chars().take(60).collect();
                            format!("{}...", head.replace('\n', " "))
                        } else {
                            agent.system_instruction.replace('\n', " ")
                        };
                        lines.push(format!(
                            "    {DIM}Instruction: {truncated_instruction}{RESET}"
                        ));
                    }
                }
                ui.push_command_output(lines.join("\n"));

                let choices = vec![
                    ChoiceItem::new("Keep current status", "keep"),
                    ChoiceItem::new("on (enable collaboration)", "on"),
                    ChoiceItem::new("off (disable collaboration)", "off"),
                ];
                if let Ok(Some(idx)) =
                    ui.prompt_choice("Toggle Collaboration Status?", "", &choices)
                {
                    if idx == 1 {
                        session.config.enable_agent_collaboration = true;
                        match mint_core::save_config(&session.config) {
                            Ok(()) => ui.push_notice("Multi-Agent collaboration set to: Enabled"),
                            Err(error) => ui.push_notice(format!("Config error: {error}")),
                        }
                    } else if idx == 2 {
                        session.config.enable_agent_collaboration = false;
                        match mint_core::save_config(&session.config) {
                            Ok(()) => ui.push_notice("Multi-Agent collaboration set to: Disabled"),
                            Err(error) => ui.push_notice(format!("Config error: {error}")),
                        }
                    }
                }
            }
            Some(SlashResult::Handled)
        }

        "/avatar" => {
            use mint_core::avatar_bridge::{AvatarBridgeConfig, fetch_channel_state};

            // Soft toggle: `avatar_signal_disabled` hides the tool while keeping
            // the token so the paired viewer never needs re-linking.
            let set_signal_disabled = |session: &mut InteractiveSession,
                                       ui: &mut dyn CommandUi,
                                       disabled: bool| {
                session.config.avatar_signal_disabled = disabled;
                match mint_core::save_config(&session.config) {
                    Ok(()) => {
                        if disabled {
                            ui.push_notice(
                                    "[Avatar] avatar_signal disabled (token kept — run /avatar to re-enable).",
                                );
                        } else {
                            ui.push_notice("[Avatar] avatar_signal enabled.");
                        }
                    }
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            };

            // Resolve to a share target ("web"/"desktop"), or bail out for the
            // No / Off / On / status / bad-usage sub-actions.
            let target: &str = match rest {
                "web" | "link web" => "web",
                "desktop" | "link desktop" => "desktop",
                "on" | "enable" => {
                    set_signal_disabled(session, ui, false);
                    return Some(SlashResult::Handled);
                }
                "off" | "disable" => {
                    set_signal_disabled(session, ui, true);
                    return Some(SlashResult::Handled);
                }
                "" | "link" => {
                    let options = vec![
                        ChoiceItem::new("Web browser", "web"),
                        ChoiceItem::new("Desktop app", "desktop"),
                        ChoiceItem::new("Off (disable avatar_signal)", "off"),
                        ChoiceItem::new("No", "no"),
                    ];
                    match ui.prompt_choice("Avatar output", "", &options) {
                        Ok(Some(idx)) => match options[idx].value.as_str() {
                            "no" => return Some(SlashResult::Handled),
                            "off" => {
                                set_signal_disabled(session, ui, true);
                                return Some(SlashResult::Handled);
                            }
                            "desktop" => "desktop",
                            _ => "web",
                        },
                        Ok(None) => return Some(SlashResult::Handled),
                        Err(e) => {
                            ui.push_notice(format!("Error selecting target: {e}"));
                            return Some(SlashResult::Handled);
                        }
                    }
                }
                "status" => {
                    let cfg = AvatarBridgeConfig::from_mint_config(&session.config);
                    if !cfg.enabled {
                        ui.push_notice("[Avatar] No token yet — run /avatar link first.");
                    } else {
                        let tool_state = if session.config.avatar_signal_disabled {
                            "disabled"
                        } else {
                            "enabled"
                        };
                        match fetch_channel_state(&cfg).await {
                            Ok(state) => {
                                let now_ms = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis() as i64)
                                    .unwrap_or(0);
                                let last_ev = state
                                    .last_agent_event_at
                                    .map(|t| format!("{}s ago", (now_ms - t).max(0) / 1000))
                                    .unwrap_or_else(|| "never".into());
                                ui.push_command_output(format!(
                                    "{DIM}[Avatar] avatar_signal tool: {tool_state}{RESET}\n\
                                     {BLUE}[Avatar] Channel status:{RESET}\n  \
                                     Model:       {}\n  \
                                     Viewers:     {}\n  \
                                     Last event:  {last_ev}",
                                    state.model.unwrap_or_else(|| "not selected".into()),
                                    state.connected_clients
                                ));
                            }
                            Err(error) => ui.push_notice(format!("[Avatar] {error}")),
                        }
                    }
                    return Some(SlashResult::Handled);
                }
                _ => {
                    ui.push_notice(
                        "Usage: /avatar [web|desktop|on|off|status] — connects agent activity to Project Avatar",
                    );
                    return Some(SlashResult::Handled);
                }
            };

            // Web / Desktop chosen — make sure the tool is on and a token exists,
            // then print the connection instructions.
            session.config.avatar_signal_disabled = false;
            if session.config.avatar_token.is_empty() {
                session.config.avatar_token = AvatarBridgeConfig::generate_token();
            }
            if let Err(error) = mint_core::save_config(&session.config) {
                ui.push_notice(format!("Config error: {error}"));
                return Some(SlashResult::Handled);
            }
            let cfg = AvatarBridgeConfig::from_mint_config(&session.config);
            let token = session.config.avatar_token.clone();
            if target == "desktop" {
                ui.push_command_output(format!(
                    "{MINT}[Avatar] Desktop app:{RESET}\n\
                     1. Open the Project Avatar desktop app.\n\
                     2. It has no address bar, so on first launch it generates its \
                     own token — paste this one into its \"Paste existing token...\" \
                     field instead so it connects to the same channel Mint pushes to:\n\
                     {DIM}{token}{RESET}\n\
                     It remembers the token after that; you won't need to paste it again."
                ));
            } else {
                ui.push_command_output(format!(
                    "{MINT}[Avatar] Share link:{RESET}\n{}",
                    cfg.share_link().expect("token was just ensured non-empty")
                ));
            }
            Some(SlashResult::Handled)
        }

        "/autoskill" => {
            let apply = |session: &mut InteractiveSession, ui: &mut dyn CommandUi, on: bool| {
                session.config.auto_skill_writing = on;
                match mint_core::save_config(&session.config) {
                    Ok(()) => ui.push_notice(format!(
                        "Skill suggestions (approval required to save) set to: {}",
                        if on { "Enabled" } else { "Disabled" }
                    )),
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            };
            if rest == "on" || rest == "off" {
                apply(session, ui, rest == "on");
            } else if !rest.is_empty() {
                ui.push_notice("Usage: /autoskill [on|off]");
            } else {
                let options = if session.config.auto_skill_writing {
                    vec![
                        ChoiceItem::new("on (current)", "on"),
                        ChoiceItem::new("off", "off"),
                    ]
                } else {
                    vec![
                        ChoiceItem::new("off (current)", "off"),
                        ChoiceItem::new("on", "on"),
                    ]
                };
                match ui.prompt_choice(
                    "Skill Suggestions",
                    "When enabled, the agent proposes a skill after a reusable task. Each proposed diff needs your approval before saving.",
                    &options,
                ) {
                    Ok(Some(idx)) => apply(session, ui, options[idx].value == "on"),
                    Ok(None) => ui.push_notice("Cancelled."),
                    Err(e) => ui.push_notice(format!("Error selecting option: {e}")),
                }
            }
            Some(SlashResult::Handled)
        }

        "/autorecall" => {
            let apply = |session: &mut InteractiveSession, ui: &mut dyn CommandUi, on: bool| {
                session.config.memory_recall = on;
                match mint_core::save_config(&session.config) {
                    Ok(()) => ui.push_notice(format!(
                        "Memory recall set to: {}",
                        if on { "Enabled" } else { "Disabled" }
                    )),
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            };
            if rest == "on" || rest == "off" {
                apply(session, ui, rest == "on");
            } else if !rest.is_empty() {
                ui.push_notice("Usage: /autorecall [on|off]");
            } else {
                let options = if session.config.memory_recall {
                    vec![
                        ChoiceItem::new("on (enable)", "on"),
                        ChoiceItem::new("off (disable)", "off"),
                    ]
                } else {
                    vec![
                        ChoiceItem::new("off (disable)", "off"),
                        ChoiceItem::new("on (enable)", "on"),
                    ]
                };
                match ui.prompt_choice(
                    "Memory Recall",
                    "When enabled, each turn full-text-searches this conversation's older messages and injects the few most relevant to what you just said.",
                    &options,
                ) {
                    Ok(Some(idx)) => apply(session, ui, options[idx].value == "on"),
                    Ok(None) => ui.push_notice("Cancelled."),
                    Err(e) => ui.push_notice(format!("Error selecting option: {e}")),
                }
            }
            Some(SlashResult::Handled)
        }

        "/autofacts" => {
            let apply = |session: &mut InteractiveSession, ui: &mut dyn CommandUi, on: bool| {
                session.config.auto_fact_extraction = on;
                match mint_core::save_config(&session.config) {
                    Ok(()) => ui.push_notice(format!(
                        "Auto fact extraction set to: {}",
                        if on { "Enabled" } else { "Disabled" }
                    )),
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            };
            if rest == "on" || rest == "off" {
                apply(session, ui, rest == "on");
            } else if !rest.is_empty() {
                ui.push_notice("Usage: /autofacts [on|off]");
            } else {
                let options = if session.config.auto_fact_extraction {
                    vec![
                        ChoiceItem::new("on (enable)", "on"),
                        ChoiceItem::new("off (disable)", "off"),
                    ]
                } else {
                    vec![
                        ChoiceItem::new("off (disable)", "off"),
                        ChoiceItem::new("on (enable)", "on"),
                    ]
                };
                match ui.prompt_choice(
                    "Auto Fact Extraction",
                    "When enabled, a turn that states a durable preference, naming, or standing instruction triggers a background pass that saves it to long-term memory.",
                    &options,
                ) {
                    Ok(Some(idx)) => apply(session, ui, options[idx].value == "on"),
                    Ok(None) => ui.push_notice("Cancelled."),
                    Err(e) => ui.push_notice(format!("Error selecting option: {e}")),
                }
            }
            Some(SlashResult::Handled)
        }

        "/factrecall" => {
            let apply = |session: &mut InteractiveSession, ui: &mut dyn CommandUi, on: bool| {
                session.config.semantic_fact_recall = on;
                match mint_core::save_config(&session.config) {
                    Ok(()) => ui.push_notice(format!(
                        "Semantic fact recall set to: {}",
                        if on { "Enabled" } else { "Disabled" }
                    )),
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            };
            if rest == "on" || rest == "off" {
                apply(session, ui, rest == "on");
            } else if !rest.is_empty() {
                ui.push_notice("Usage: /factrecall [on|off]");
            } else {
                let options = if session.config.semantic_fact_recall {
                    vec![
                        ChoiceItem::new("on (enable)", "on"),
                        ChoiceItem::new("off (disable)", "off"),
                    ]
                } else {
                    vec![
                        ChoiceItem::new("off (disable)", "off"),
                        ChoiceItem::new("on (enable)", "on"),
                    ]
                };
                match ui.prompt_choice(
                    "Semantic Fact Recall",
                    "When your stored facts overflow their per-turn budget, this fills the overflow with the facts most relevant to your message instead of just the newest ones (the newest few are always kept).",
                    &options,
                ) {
                    Ok(Some(idx)) => apply(session, ui, options[idx].value == "on"),
                    Ok(None) => ui.push_notice("Cancelled."),
                    Err(e) => ui.push_notice(format!("Error selecting option: {e}")),
                }
            }
            Some(SlashResult::Handled)
        }

        "/remember" => {
            let (first, tail) = rest
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((rest, ""));
            let (scope, project_path, body) = if first.eq_ignore_ascii_case("here") {
                (
                    "project",
                    Some(session.current_dir.to_string_lossy().into_owned()),
                    tail,
                )
            } else {
                ("user", None, rest)
            };
            if body.is_empty() {
                ui.push_notice("Usage: /remember [here] <text>");
                return Some(SlashResult::Handled);
            }
            match MemoryStore::open_default() {
                Ok(memory) => {
                    match memory.add_fact(scope, project_path.as_deref(), body, None, None) {
                        Ok(Some(_)) => ui.push_notice(format!(
                            "Remembered{}.",
                            if scope == "project" {
                                " (this project)"
                            } else {
                                ""
                            }
                        )),
                        Ok(None) => ui.push_notice("Already remembered."),
                        Err(e) => ui.push_notice(format!("Error: {e}")),
                    }
                }
                Err(e) => ui.push_notice(format!("Memory error: {e}")),
            }
            Some(SlashResult::Handled)
        }

        "/image-provider" => {
            let mut available = Vec::new();
            if !session.config.api_key.trim().is_empty() {
                available.push("nanobanana");
            }
            if !session.config.openai_api_key.trim().is_empty() {
                available.push("dalle");
            }
            if !session.config.stability_api_key.trim().is_empty() {
                available.push("stability");
            }
            if !session.config.ideogram_api_key.trim().is_empty() {
                available.push("ideogram");
            }
            if !session.config.replicate_api_key.trim().is_empty() {
                available.push("replicate");
            }
            if !session.config.bfl_api_key.trim().is_empty() {
                available.push("bfl");
            }
            if available.is_empty() {
                available.push("nanobanana");
            }

            let selected_provider = if rest.is_empty() {
                let mut options: Vec<ChoiceItem> =
                    available.iter().map(|s| ChoiceItem::new(*s, *s)).collect();
                if let Some(pos) = options
                    .iter()
                    .position(|o| o.value == session.config.image_gen_provider)
                    && pos > 0
                {
                    let item = options.remove(pos);
                    options.insert(0, item);
                }
                match ui.prompt_choice("Select Image Generation provider", "", &options) {
                    Ok(Some(idx)) => Some(options[idx].value.clone()),
                    Ok(None) => {
                        ui.push_notice("Cancelled image provider selection.");
                        None
                    }
                    Err(e) => {
                        ui.push_notice(format!("Error selecting provider: {e}"));
                        None
                    }
                }
            } else if available.contains(&rest) {
                Some(rest.to_owned())
            } else {
                ui.push_notice(format!("Provider '{rest}' is not configured or invalid."));
                None
            };

            if let Some(provider) = selected_provider {
                ui.set_status(vec![format!(
                    "Fetching available image models for {provider}..."
                )]);
                let mut model_options =
                    mint_core::media::image_models::image_model_options_for_provider_async(
                        &session.config,
                        &provider,
                    )
                    .await;
                ui.clear_status();

                let current_model =
                    mint_core::media::image_models::active_image_model_for_provider(
                        &session.config,
                        &provider,
                    )
                    .to_string();
                if !current_model.is_empty() && !model_options.iter().any(|m| m == &current_model) {
                    model_options.insert(0, current_model.clone());
                }

                if !model_options.is_empty() {
                    let mut choices: Vec<ChoiceItem> = model_options
                        .iter()
                        .map(|m| ChoiceItem::new(m.clone(), m.clone()))
                        .collect();
                    if let Some(pos) = choices.iter().position(|c| c.value == current_model)
                        && pos > 0
                    {
                        let item = choices.remove(pos);
                        choices.insert(0, item);
                    }
                    match ui.prompt_choice(
                        &format!(
                            "Select {} model",
                            mint_core::media::image_models::image_provider_display_name(&provider)
                        ),
                        "",
                        &choices,
                    ) {
                        Ok(Some(idx)) => {
                            mint_core::media::image_models::set_active_image_provider_model(
                                &mut session.config,
                                &provider,
                                Some(&choices[idx].value),
                            );
                        }
                        Ok(None) => {
                            mint_core::media::image_models::set_active_image_provider_model(
                                &mut session.config,
                                &provider,
                                None,
                            );
                        }
                        Err(e) => {
                            ui.push_notice(format!("Error selecting image model: {e}"));
                        }
                    }
                } else {
                    mint_core::media::image_models::set_active_image_provider_model(
                        &mut session.config,
                        &provider,
                        None,
                    );
                }

                match mint_core::save_config(&session.config) {
                    Ok(()) => {
                        let active =
                            mint_core::media::image_models::active_image_model_for_provider(
                                &session.config,
                                &provider,
                            );
                        ui.push_notice(format!(
                            "Switched default image provider to: {} • {}",
                            mint_core::media::image_models::image_provider_display_name(&provider),
                            active
                        ));
                    }
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            }
            Some(SlashResult::Handled)
        }

        "/video-provider" => {
            let mut available = Vec::new();
            if !session.config.api_key.trim().is_empty() || std::env::var("GEMINI_API_KEY").is_ok()
            {
                available.push("veo");
            }
            if available.is_empty() {
                available.push("veo");
            }

            let selected_provider = if rest.is_empty() {
                let options = vec![ChoiceItem::new("Google Veo (Gemini Videos)", "veo")];
                match ui.prompt_choice("Select Video Generation provider", "", &options) {
                    Ok(Some(idx)) => Some(options[idx].value.clone()),
                    Ok(None) => {
                        ui.push_notice("Cancelled video provider selection.");
                        None
                    }
                    Err(e) => {
                        ui.push_notice(format!("Error selecting provider: {e}"));
                        None
                    }
                }
            } else if rest == "veo" || rest == "Google Veo (Gemini Videos)" {
                Some("veo".to_string())
            } else {
                ui.push_notice(format!("Provider '{rest}' is not configured or invalid."));
                None
            };

            if let Some(provider) = selected_provider {
                session.config.extra.insert(
                    "videoGenProvider".to_string(),
                    serde_json::Value::String(provider.clone()),
                );
                match mint_core::save_config(&session.config) {
                    Ok(()) => {
                        let display_name = if provider == "veo" {
                            "Google Veo (Gemini Videos)"
                        } else {
                            &provider
                        };
                        ui.push_notice(format!(
                            "Switched default video provider to: {display_name}"
                        ));
                    }
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            }
            Some(SlashResult::Handled)
        }

        "/search-provider" | "/searchProvider" => {
            let mut available: Vec<(&str, &str)> = Vec::new();
            let google_configured = session
                .config
                .extra
                .get("googleSearchApiKey")
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.trim().is_empty())
                && session
                    .config
                    .extra
                    .get("googleSearchCx")
                    .and_then(|v| v.as_str())
                    .is_some_and(|v| !v.trim().is_empty());
            if google_configured {
                available.push(("google", "Google Search API"));
            }
            if session
                .config
                .extra
                .get("braveSearchApiKey")
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.trim().is_empty())
            {
                available.push(("brave", "Brave Search API"));
            }
            if session
                .config
                .extra
                .get("searxngBaseUrl")
                .and_then(|v| v.as_str())
                .is_some_and(|v| !v.trim().is_empty())
            {
                available.push(("searxng", "SearXNG (self-hosted)"));
            }

            if available.is_empty() {
                ui.push_notice(
                    "No search provider is configured yet. Run onboarding or set a Google/Brave key or SearXNG URL in Settings first.",
                );
                return Some(SlashResult::Handled);
            }

            let current_provider = session
                .config
                .extra
                .get("searchProvider")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let selected_provider = if rest.is_empty() {
                let mut options: Vec<ChoiceItem> = available
                    .iter()
                    .map(|(key, label)| ChoiceItem::new(*label, *key))
                    .collect();
                if let Some(pos) = options.iter().position(|o| o.value == current_provider)
                    && pos > 0
                {
                    let item = options.remove(pos);
                    options.insert(0, item);
                }
                match ui.prompt_choice("Select Web Search provider", "", &options) {
                    Ok(Some(idx)) => Some(options[idx].value.clone()),
                    Ok(None) => {
                        ui.push_notice("Cancelled search provider selection.");
                        None
                    }
                    Err(e) => {
                        ui.push_notice(format!("Error selecting provider: {e}"));
                        None
                    }
                }
            } else if let Some((key, _)) = available
                .iter()
                .find(|(key, label)| *key == rest || *label == rest)
            {
                Some(key.to_string())
            } else {
                ui.push_notice(format!("Provider '{rest}' is not configured or invalid."));
                None
            };

            if let Some(provider) = selected_provider {
                session.config.extra.insert(
                    "searchProvider".to_string(),
                    serde_json::Value::String(provider.clone()),
                );
                match mint_core::save_config(&session.config) {
                    Ok(()) => {
                        let display_name = available
                            .iter()
                            .find(|(key, _)| *key == provider)
                            .map(|(_, label)| *label)
                            .unwrap_or(&provider);
                        ui.push_notice(format!(
                            "Switched default web search provider to: {display_name}"
                        ));
                    }
                    Err(error) => ui.push_notice(format!("Config error: {error}")),
                }
            }
            Some(SlashResult::Handled)
        }

        "/bg" => {
            if rest.is_empty() {
                ui.push_notice("Usage: /bg <query>");
                return Some(SlashResult::Handled);
            }
            let id = session
                .jobs
                .spawn(&session.config, &session.current_dir, rest);
            ui.push_notice(format!(
                "Started background job #{id}. Keep chatting — check on it with /jobs, or view its result with /jobs show {id}."
            ));
            Some(SlashResult::Handled)
        }

        "/bg-task" => {
            if rest.is_empty() {
                ui.push_notice("Usage: /bg-task <task prompt>");
                return Some(SlashResult::Handled);
            }
            match mint_core::start_worktree_task(&session.current_dir, rest, &session.config, None)
            {
                Ok(task) => {
                    ui.push_notice(format!(
                        "Started worktree task {} on branch {} ({}). Check status with /tasks.",
                        task.id, task.branch_name, task.worktree_path
                    ));
                }
                Err(err) => ui.push_command_output(format!("Failed to start worktree task: {err}")),
            }
            Some(SlashResult::Handled)
        }

        "/tasks" => {
            let (sub, arg) = rest
                .split_once(char::is_whitespace)
                .map(|(s, a)| (s, a.trim()))
                .unwrap_or((rest, ""));
            match sub {
                "" => match mint_core::list_worktree_tasks(Some(&session.current_dir)) {
                    Ok(tasks) if tasks.is_empty() => {
                        ui.push_notice("No worktree tasks yet. Start one with /bg-task <prompt>.");
                    }
                    Ok(tasks) => {
                        let mut lines = vec![format!("{BLUE}Autonomous Worktree Tasks{RESET}")];
                        for t in &tasks {
                            let status = t.status.as_str();
                            let preview: String = t.prompt.chars().take(48).collect();
                            lines.push(format!(
                                "  {}  [{}]  {}  — {}",
                                t.id, status, t.branch_name, preview
                            ));
                        }
                        lines.push(format!(
                            "{DIM}Commands: /tasks diff <id> | /tasks merge <id> | /tasks discard <id> | /tasks cancel <id>{RESET}"
                        ));
                        ui.push_command_output(lines.join("\n"));
                    }
                    Err(err) => ui.push_command_output(format!("Failed to list tasks: {err}")),
                },
                "diff" if !arg.is_empty() => match mint_core::get_worktree_task_diff(arg) {
                    Ok(changes) if changes.is_empty() => {
                        ui.push_notice(format!("No changes in worktree task {arg}."));
                    }
                    Ok(changes) => {
                        let mut lines = vec![format!("{BLUE}Worktree diff for {arg}{RESET}")];
                        for ch in &changes {
                            lines.push(format!(
                                "  {} (+{} / -{})",
                                ch.path, ch.additions, ch.deletions
                            ));
                        }
                        ui.push_command_output(lines.join("\n"));
                    }
                    Err(err) => ui.push_command_output(format!("Diff error: {err}")),
                },
                "merge" if !arg.is_empty() => match mint_core::merge_worktree_task(arg) {
                    Ok(outcome) => {
                        ui.push_notice(format!(
                            "Merged task {arg} ({} files changed, commit {}).",
                            outcome.files_changed, outcome.merged_commit
                        ));
                    }
                    Err(err) => ui.push_command_output(format!("Merge failed: {err}")),
                },
                "discard" if !arg.is_empty() => match mint_core::discard_worktree_task(arg) {
                    Ok(()) => ui.push_notice(format!("Discarded worktree task {arg}.")),
                    Err(err) => ui.push_command_output(format!("Discard failed: {err}")),
                },
                "cancel" if !arg.is_empty() => match mint_core::cancel_worktree_task(arg) {
                    Ok(true) => ui.push_notice(format!("Cancelled worktree task {arg}.")),
                    Ok(false) => ui.push_notice(format!("Worktree task {arg} not found.")),
                    Err(err) => ui.push_command_output(format!("Cancel failed: {err}")),
                },
                _ => {
                    ui.push_notice(
                        "Usage: /tasks | /tasks diff <id> | /tasks merge <id> | /tasks discard <id> | /tasks cancel <id>",
                    );
                }
            }
            Some(SlashResult::Handled)
        }

        "/jobs" => {
            if rest.is_empty() {
                let list = session.jobs.list();
                if list.is_empty() {
                    ui.push_notice("No background jobs yet. Start one with /bg <query>.");
                } else {
                    let mut lines = vec![format!("{BLUE}Background jobs{RESET}")];
                    for job in &list {
                        let status_str = match job.status {
                            JobStatus::Running => format!("{MINT}running{RESET}"),
                            JobStatus::Done => "done".to_string(),
                            JobStatus::Failed => format!("{ERROR}failed{RESET}"),
                            JobStatus::Cancelled => format!("{DIM}cancelled{RESET}"),
                        };
                        let preview: String = job.query.chars().take(50).collect();
                        let suffix = if job.query.chars().count() > 50 {
                            "…"
                        } else {
                            ""
                        };
                        lines.push(format!(
                            "  #{:<3} [{status_str}] {DIM}{:>4}s{RESET}  {preview}{suffix}",
                            job.id,
                            job.elapsed_secs(),
                        ));
                    }
                    ui.push_command_output(lines.join("\n"));
                }
                return Some(SlashResult::Handled);
            }

            let (sub, arg) = rest
                .split_once(char::is_whitespace)
                .map(|(s, a)| (s, a.trim()))
                .unwrap_or((rest, ""));

            match sub {
                "show" => match arg.parse::<u32>().ok().and_then(|id| session.jobs.show(id)) {
                    Some(job) => {
                        let mut lines = vec![
                            format!("{BLUE}Job #{} — {}{RESET}", job.id, job.status),
                            format!("{DIM}Query:{RESET} {}", job.query),
                        ];
                        match job.result {
                            Some(result) => {
                                lines.push(String::new());
                                lines.push(result);
                            }
                            None => {
                                lines.push(format!("{DIM}(still running — no result yet){RESET}"))
                            }
                        }
                        ui.push_command_output(lines.join("\n"));
                    }
                    None => ui.push_notice("No such job."),
                },
                "cancel" => match arg.parse::<u32>().ok() {
                    Some(id) if session.jobs.cancel(id) => {
                        ui.push_notice(format!("Cancelling job #{id}..."));
                    }
                    _ => ui.push_notice("No such running job."),
                },
                _ => ui.push_notice("Usage: /jobs [show <id>|cancel <id>]"),
            }
            Some(SlashResult::Handled)
        }

        "/shells" => {
            if rest.is_empty() || rest == "all" {
                let jobs: Vec<_> = mint_core::bg_shell::list_jobs()
                    .into_iter()
                    .filter(|job| rest == "all" || job.workspace == session.current_dir)
                    .collect();
                if jobs.is_empty() {
                    ui.push_notice(
                        "No background shell jobs. The agent starts one when it calls run_shell with background: true."
                    );
                } else {
                    let mut lines = vec![format!("{BLUE}Background shell jobs{RESET}")];
                    for job in &jobs {
                        let status_str = match &job.status {
                            mint_core::bg_shell::JobStatus::Running => {
                                format!("{MINT}running{RESET}")
                            }
                            mint_core::bg_shell::JobStatus::Stopping => "stopping".to_string(),
                            mint_core::bg_shell::JobStatus::Exited(0) => "exited(0)".to_string(),
                            mint_core::bg_shell::JobStatus::Exited(code) => {
                                format!("{ERROR}exited({code}){RESET}")
                            }
                            mint_core::bg_shell::JobStatus::Killed => {
                                format!("{DIM}killed{RESET}")
                            }
                            mint_core::bg_shell::JobStatus::Failed(err) => {
                                format!("{ERROR}failed: {err}{RESET}")
                            }
                        };
                        let preview: String = job.command.chars().take(50).collect();
                        let suffix = if job.command.chars().count() > 50 {
                            "…"
                        } else {
                            ""
                        };
                        lines.push(format!(
                            "  {:<6} [{status_str}] {DIM}{:>4}s{RESET}  {preview}{suffix} · {}",
                            job.id,
                            job.elapsed_secs,
                            job.workspace.display(),
                        ));
                        if let Some(url) = &job.server_url {
                            lines.push(format!("    Ready URL: {url}"));
                        }
                    }
                    ui.push_command_output(lines.join("\n"));
                }
                return Some(SlashResult::Handled);
            }

            let (sub, arg) = rest
                .split_once(char::is_whitespace)
                .map(|(s, a)| (s, a.trim()))
                .unwrap_or((rest, ""));

            match sub {
                "stop" if arg.is_empty() => {
                    match mint_core::bg_shell::shells_command(
                        "stop",
                        &session.current_dir,
                        &None,
                        &session.config,
                    ) {
                        Ok(message) => ui.push_notice(message),
                        Err(error) => ui.push_notice(error.to_string()),
                    }
                }
                "show" if !arg.is_empty() => match mint_core::bg_shell::snapshot(arg) {
                    Ok(job) => {
                        let mut lines =
                            vec![format!("{BLUE}Job {} — {}{RESET}", job.id, job.command)];
                        lines.push(format!("Status: {:?} · {}s", job.status, job.elapsed_secs));
                        if let Some(url) = &job.server_url {
                            lines.push(format!("Ready URL: {url}"));
                        }
                        if let Some(pid) = job.pid {
                            lines.push(format!(
                                "{DIM}pid: {pid}  cwd: {}{RESET}",
                                job.cwd.display()
                            ));
                        }
                        lines.push(format!("{DIM}stdout:{RESET}\n{}", job.stdout));
                        lines.push(format!("{DIM}stderr:{RESET}\n{}", job.stderr));
                        if job.truncated {
                            lines.push("[Older output truncated]".into());
                        }
                        ui.push_command_output(lines.join("\n"));
                    }
                    Err(_) => ui.push_notice("No such job."),
                },
                "kill" | "stop" if !arg.is_empty() => match mint_core::bg_shell::kill_job(arg) {
                    Ok(msg) => ui.push_notice(msg),
                    Err(_) => ui.push_notice("No such job."),
                },
                _ => ui.push_notice("Usage: /shells [all|show <id>|stop [<id>]|kill <id>]"),
            }
            Some(SlashResult::Handled)
        }

        "/clear" | "/reset" => {
            let choice = ui
                .prompt_confirm("Clear conversation history?", false)
                .unwrap_or(false);
            if choice {
                clear_last_thought();
                session.history.clear();
                ui.clear_transcript();
                if let Ok(memory) = MemoryStore::open_default() {
                    match memory.clear_interactions_for_chat(&session.chat_id) {
                        Ok(count) => {
                            ui.push_notice(format!("Cleared {count} interactions for session."));
                        }
                        Err(error) => ui.push_notice(format!("Memory error: {error}")),
                    }
                }
                ui.push_notice("Conversation context cleared.");
            } else {
                ui.push_notice("Cancelled.");
            }
            Some(SlashResult::Handled)
        }

        "/cd" => {
            if rest.is_empty() {
                println!("{WARN}/cd requires a path{RESET}\n");
            } else {
                let new_dir = PathBuf::from(rest);
                if new_dir.is_dir() {
                    session.current_dir = new_dir.canonicalize().unwrap_or(new_dir);
                    println!(
                        "{DIM}Workspace: {}{RESET}\n",
                        format_workspace_with_branch(&session.current_dir)
                    );
                } else {
                    println!("{ERROR}Directory not found:{RESET} {rest}\n");
                }
            }
            Some(SlashResult::Handled)
        }

        "/branch" => Some(handle_branch_slash(session, ui, rest)),
        "/commit" => {
            let (push, msg_arg) = if rest == "push" {
                (true, "")
            } else if let Some(after) = rest.strip_prefix("push ") {
                (true, after.trim())
            } else {
                (false, rest)
            };
            let msg = if msg_arg.is_empty() {
                match mint_core::generate_commit_message(&session.current_dir, None) {
                    Ok(m) => m,
                    Err(err) => {
                        ui.push_command_output(format!("Cannot generate commit message: {err}"));
                        return Some(SlashResult::Handled);
                    }
                }
            } else {
                msg_arg.to_string()
            };
            match mint_core::commit_workspace(&session.current_dir, &msg, push) {
                Ok(outcome) => {
                    let push_note = if outcome.pushed { " and pushed" } else { "" };
                    ui.push_notice(format!(
                        "Committed{} on {} ({}): {}",
                        push_note, outcome.branch, outcome.commit_hash, outcome.message
                    ));
                }
                Err(err) => ui.push_command_output(format!("Commit failed: {err}")),
            }
            Some(SlashResult::Handled)
        }

        "/veo" => {
            if rest.is_empty() {
                println!(
                    "{WARN}Usage: /veo <prompt> [--aspect <ratio>] [--duration <secs>]{RESET}\n"
                );
            } else {
                let mut prompt = rest.to_string();
                let mut aspect = "16:9".to_string();
                let mut duration = 5;

                // Simple flag parsing
                if let Some(pos) = prompt.find("--aspect") {
                    let rest_str = prompt[pos..].to_string();
                    let mut parts = rest_str.split_whitespace();
                    parts.next(); // Skip --aspect
                    if let Some(val) = parts.next() {
                        aspect = val.to_string();
                    }
                    prompt = prompt[..pos].trim().to_string();
                }
                if let Some(pos) = prompt.find("--duration") {
                    let rest_str = prompt[pos..].to_string();
                    let mut parts = rest_str.split_whitespace();
                    parts.next(); // Skip --duration
                    if let Some(val) = parts.next() {
                        if let Ok(parsed) = val.parse::<u32>() {
                            duration = parsed;
                        }
                    }
                    prompt = prompt[..pos].trim().to_string();
                }

                use indicatif::{ProgressBar, ProgressStyle};
                let spinner = ProgressBar::new_spinner();
                spinner.set_style(
                    ProgressStyle::default_spinner()
                        .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏")
                        .template("{spinner:.magenta} {msg}")
                        .unwrap(),
                );
                let gen_request = mint_core::VideoGenRequest {
                    prompt: prompt.clone(),
                    negative_prompt: None,
                    aspect_ratio: aspect.clone(),
                    duration,
                    model: None,
                    provider: "veo".to_string(),
                };

                match mint_core::generate_video(&session.config, &gen_request).await {
                    Ok(result) => {
                        spinner.finish_and_clear();
                        if let Some(video) = result.videos.first() {
                            println!("{MINT}✓ Video generated successfully!{RESET}");
                            println!("{MINT}Saved to: {}{RESET}\n", video.path.display());
                        } else {
                            println!("{ERROR}✗ Video generation returned no videos.{RESET}\n");
                        }
                    }
                    Err(e) => {
                        spinner.finish_and_clear();
                        println!("{ERROR}✗ Video generation failed: {e}{RESET}\n");
                    }
                }
            }
            Some(SlashResult::Handled)
        }

        "/image" => {
            let (img_path, prompt) = parse_path_and_prompt(rest);

            if img_path.is_empty() {
                println!("{WARN}/image usage: /image <path> [prompt]{RESET}\n");
                return Some(SlashResult::Handled);
            }
            match image::load_image_as_data_uri(std::path::Path::new(&img_path)) {
                Ok(uri) => {
                    if let Some(ref mut current) = session.pending_image {
                        current.push(' ');
                        current.push_str(&uri);
                    } else {
                        session.pending_image = Some(uri);
                    }
                    if prompt.is_empty() {
                        println!("{DIM}Image attached — type your prompt and press Enter{RESET}\n");
                        Some(SlashResult::Handled)
                    } else {
                        Some(SlashResult::ForwardToAgent(prompt.to_owned()))
                    }
                }
                Err(e) => {
                    println!("{ERROR}Failed to load image:{RESET} {e}\n");
                    Some(SlashResult::Handled)
                }
            }
        }

        "/edit-image" => {
            let (img_path, instruction) = parse_path_and_prompt(rest);

            if img_path.is_empty() || instruction.is_empty() {
                println!("{WARN}Usage: /edit-image <image_path> <editing instruction>{RESET}\n");
                return Some(SlashResult::Handled);
            }
            match image::load_image_as_data_uri(std::path::Path::new(&img_path)) {
                Ok(uri) => {
                    println!(
                        "{DIM}Editing image with prompt: \"{}\"...{RESET}",
                        instruction
                    );
                    let req = mint_core::ImageGenRequest {
                        prompt: instruction.to_owned(),
                        negative_prompt: None,
                        aspect_ratio: None,
                        num_images: Some(1),
                        model: None,
                        provider: None,
                        image_data_uri: Some(uri),
                        mask_data_uri: None,
                        mode: Some("edit".to_owned()),
                    };
                    match mint_core::image_workflow::generate_and_save_images(&session.config, &req)
                        .await
                    {
                        Ok(resp) => {
                            if let Some(first) = resp.images.first() {
                                println!(
                                    "{DIM}Image edited successfully using {} ({}){RESET}\n",
                                    resp.provider, resp.model
                                );
                                println!("{DIM}Saved image: {}{RESET}\n", first.path.display());
                            }
                        }
                        Err(e) => {
                            println!("{ERROR}Image editing failed: {e}{RESET}\n");
                        }
                    }
                }
                Err(e) => {
                    println!("{ERROR}Failed to load image: {e}{RESET}\n");
                }
            }
            Some(SlashResult::Handled)
        }

        "/generate-image" | "/gen-image" => {
            let prompt = rest.trim();
            if prompt.is_empty() {
                println!("{WARN}Usage: /generate-image <prompt>{RESET}\n");
                Some(SlashResult::Handled)
            } else {
                Some(SlashResult::ForwardToAgent(format!(
                    "Generate an image of {}",
                    prompt
                )))
            }
        }

        "/paste" => match image::read_clipboard_image() {
            Ok(Some(uri)) => {
                if let Some(ref mut current) = session.pending_image {
                    current.push(' ');
                    current.push_str(&uri);
                } else {
                    session.pending_image = Some(uri);
                }
                if rest.is_empty() {
                    println!(
                        "{DIM}Clipboard image attached — type your prompt and press Enter{RESET}\n"
                    );
                    Some(SlashResult::Handled)
                } else {
                    Some(SlashResult::ForwardToAgent(rest.to_owned()))
                }
            }
            Ok(None) => {
                println!("{WARN}No image found in clipboard.{RESET}\n");
                Some(SlashResult::Handled)
            }
            Err(e) => {
                println!("{ERROR}Clipboard error:{RESET} {e}\n");
                Some(SlashResult::Handled)
            }
        },

        "/learn" => {
            if rest.is_empty() {
                let unique_skills = match MemoryStore::open_default()
                    .map_err(|e| e.to_string())
                    .and_then(|memory| {
                        mint_core::skill_inventory::list_available_skills(
                            &memory,
                            Some(&session.current_dir),
                        )
                        .map_err(|e| e.to_string())
                    }) {
                    Ok(skills) => skills,
                    Err(error) => {
                        println!("{ERROR}Error loading skills: {error}{RESET}\n");
                        return Some(SlashResult::Handled);
                    }
                };
                if unique_skills.is_empty() {
                    println!(
                        "No learned skills found in workspace: {}. Use '/learn <path>' to add one.\n",
                        session.current_dir.display()
                    );
                } else {
                    println!(
                        "Learned AI Skills (Workspace: {}):",
                        session.current_dir.display()
                    );
                    for entry in &unique_skills {
                        let skill = &entry.skill;
                        let name = &skill.name;
                        let loc = match entry.location {
                            mint_core::skill_inventory::SkillLocation::Database => "Taught",
                            mint_core::skill_inventory::SkillLocation::Global => "Global",
                            mint_core::skill_inventory::SkillLocation::Workspace => "Workspace",
                        };
                        if loc == "Taught" {
                            println!("  ● [{}] {}", loc, name);
                        } else {
                            println!("  ● [{}] {} (Source: {})", loc, name, skill.source_path);
                        }
                    }
                    println!();
                }
            } else {
                let path = PathBuf::from(rest);
                let path = if path.is_absolute() {
                    path
                } else {
                    session.current_dir.join(path)
                };
                match crate::skills::learn(&path) {
                    Ok(skill) => println!(
                        "{DIM}Learned skill: {} ({}){RESET}\n",
                        skill.name, skill.source_path
                    ),
                    Err(error) => println!("{ERROR}Learn error:{RESET} {error}\n"),
                }
            }
            Some(SlashResult::Handled)
        }

        "/skill" => {
            let (subcmd, args) = rest
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((rest, ""));

            match subcmd {
                "" | "list" => {
                    match ui.show_memory_popup(
                        &mut session.config,
                        &session.current_dir,
                        super::super::chat_tui::MemoryPopupTab::Skills,
                    ) {
                        Ok(true) => return Some(SlashResult::Handled),
                        Ok(false) => {} // Classic CLI fallback below
                        Err(error) => {
                            ui.report_error(&error);
                            return Some(SlashResult::Handled);
                        }
                    }
                    let skills = load_all_available_skills(&session.current_dir);
                    if skills.is_empty() {
                        println!(
                            "No skills found in workspace: {}. Use `/skill add <path|github-repo|url>` to add one.\n",
                            session.current_dir.display()
                        );
                    } else {
                        println!("Skills (Workspace: {}):", session.current_dir.display());
                        for skill in &skills {
                            let loc = if skill.source_path.contains("/.config/mint/mint-skills") {
                                "Global"
                            } else if skill.source_path.contains("/skills")
                                || skill.source_path.contains("/.agents/skills")
                            {
                                "Workspace"
                            } else {
                                "Taught"
                            };
                            println!("  ● [{}] {}", loc, skill.name);
                        }
                        println!();
                    }
                }
                "add" | "install" => {
                    if args.is_empty() {
                        println!(
                            "{WARN}/skill add <path> requires a path to a skill file or folder{RESET}\n"
                        );
                    } else {
                        // First whitespace-separated token is the source;
                        // anything after is forwarded to `npx skills` as-is
                        // (e.g. `/skill add owner/repo --skill find-skills`).
                        let mut tokens = args.split_whitespace();
                        let source = tokens.next().unwrap_or("");
                        let extra_args: Vec<&str> = tokens.collect();
                        match crate::skills::add(source, &extra_args, &session.current_dir) {
                            Ok(msg) => println!("{DIM}{msg}{RESET}\n"),
                            Err(msg) => println!("{ERROR}{msg}{RESET}\n"),
                        }
                    }
                }
                _ => {
                    println!(
                        "{WARN}Usage: /skill [list] | /skill add <path> (or /skill install <path>) — <path> \
                         can also be a GitHub repo (owner/repo) or URL, resolved via `npx skills`{RESET}\n"
                    );
                }
            }
            Some(SlashResult::Handled)
        }

        "/memory" => {
            let (subcmd, args) = rest
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((rest, ""));
            if matches!(subcmd, "" | "list" | "facts" | "skills") {
                let tab = if subcmd == "skills" {
                    super::super::chat_tui::MemoryPopupTab::Skills
                } else {
                    super::super::chat_tui::MemoryPopupTab::Facts
                };
                match ui.show_memory_popup(&mut session.config, &session.current_dir, tab) {
                    Ok(true) => return Some(SlashResult::Handled),
                    Ok(false) => {} // Classic CLI fallback below
                    Err(error) => {
                        ui.report_error(&error);
                        return Some(SlashResult::Handled);
                    }
                }
            }
            let memory = match MemoryStore::open_default() {
                Ok(m) => m,
                Err(e) => {
                    println!("{ERROR}Memory error:{RESET} {e}\n");
                    return Some(SlashResult::Handled);
                }
            };
            match subcmd {
                "list" | "" => match memory.recent_interactions_for_chat(
                    &mint_core::scoped_chat_id(
                        CHAT_CLI_ID,
                        Some(&session.current_dir.to_string_lossy()),
                    ),
                    10,
                ) {
                    Ok(items) => {
                        if items.is_empty() {
                            println!("{DIM}No interactions yet.{RESET}\n");
                        } else {
                            println!("\n{BLUE}Recent interactions:{RESET}");
                            for item in items.iter().rev() {
                                let local_time =
                                    chrono::DateTime::parse_from_rfc3339(&item.created_at)
                                        .map(|dt| {
                                            dt.with_timezone(&chrono::Local)
                                                .format("%Y-%m-%d %H:%M")
                                                .to_string()
                                        })
                                        .unwrap_or_else(|_| {
                                            item.created_at[..16.min(item.created_at.len())]
                                                .to_string()
                                        });
                                println!(
                                    "  {DIM}[{}]{RESET} {BLUE}You:{RESET} {}",
                                    local_time,
                                    if item.user_text.chars().count() > 80 {
                                        let short: String =
                                            item.user_text.chars().take(80).collect();
                                        format!("{}…", short)
                                    } else {
                                        item.user_text.clone()
                                    }
                                );
                            }
                            println!();
                        }
                    }
                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                },
                "get" => {
                    if args.is_empty() {
                        println!("{WARN}/memory get <key>{RESET}\n");
                    } else {
                        match memory.get_profile(args) {
                            Ok(Some(val)) => println!("{val}\n"),
                            Ok(None) => println!("{DIM}(not set){RESET}\n"),
                            Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                        }
                    }
                }
                "set" => {
                    let (key, val) = args
                        .split_once(char::is_whitespace)
                        .map(|(k, v)| (k, v.trim()))
                        .unwrap_or((args, ""));
                    if key.is_empty() {
                        println!("{WARN}/memory set <key> <value>{RESET}\n");
                    } else {
                        match memory.set_profile(key, val) {
                            Ok(()) => println!("{DIM}Stored {key}.{RESET}\n"),
                            Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                        }
                    }
                }
                "skills" => match memory.learned_skills(20) {
                    Ok(skills) => {
                        if skills.is_empty() {
                            println!("{DIM}No learned skills.{RESET}\n");
                        } else {
                            println!("\n{BLUE}Learned skills:{RESET}");
                            for s in &skills {
                                println!("  [{}] {} — {}", s.id, s.name, s.source_path);
                            }
                            println!();
                        }
                    }
                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                },
                "clear" => match memory.clear_interactions_for_chat(&mint_core::scoped_chat_id(
                    CHAT_CLI_ID,
                    Some(&session.current_dir.to_string_lossy()),
                )) {
                    Ok(count) => println!("{DIM}Cleared {count} interactions.{RESET}\n"),
                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                },
                "facts" => match memory.list_facts(50) {
                    Ok(facts) => {
                        if facts.is_empty() {
                            println!(
                                "{DIM}No stored facts yet. Add one with /remember <text>.{RESET}\n"
                            );
                        } else {
                            println!("\n{BLUE}Stored facts:{RESET}");
                            for f in &facts {
                                let owner = match &f.agent_id {
                                    Some(name) => format!("via {name}"),
                                    None if f.scope == "project" => "project".to_string(),
                                    None => "global".to_string(),
                                };
                                println!("  {DIM}[{}] ({}){RESET} {}", f.id, owner, f.body);
                            }
                            println!();
                        }
                    }
                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                },
                "forget" => {
                    if args.is_empty() {
                        println!("{WARN}/memory forget <id-or-text>{RESET}\n");
                    } else {
                        match memory.forget_fact(args) {
                            Ok(0) => println!("{DIM}Nothing matched {args}.{RESET}\n"),
                            Ok(n) => println!("{DIM}Forgot {n} fact(s).{RESET}\n"),
                            Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                        }
                    }
                }
                "promote" => match args.parse::<i64>() {
                    Ok(id) => match memory.promote_fact(id) {
                        Ok(true) => {
                            println!("{DIM}Promoted fact {id} to shared memory.{RESET}\n")
                        }
                        Ok(false) => println!(
                            "{DIM}Fact {id} is not a subagent-scoped fact (nothing to promote).{RESET}\n"
                        ),
                        Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                    },
                    Err(_) => println!("{WARN}/memory promote <id>{RESET}\n"),
                },
                _ => println!(
                    "{WARN}/memory usage: list | facts | forget <id> | promote <id> | clear | get <key> | set <key> <val> | skills{RESET}\n"
                ),
            }
            Some(SlashResult::Handled)
        }

        "/trajectory" => {
            let memory = match MemoryStore::open_default() {
                Ok(m) => m,
                Err(e) => {
                    println!("{ERROR}Memory error:{RESET} {e}\n");
                    return Some(SlashResult::Handled);
                }
            };
            let chat_id = mint_core::scoped_chat_id(
                CHAT_CLI_ID,
                Some(&session.current_dir.to_string_lossy()),
            );
            let (subcmd, args) = rest
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((rest, ""));

            match subcmd {
                "export" => {
                    let (run_id_opt, path_opt) = if args.is_empty() {
                        (None, None)
                    } else if args.starts_with("run-") {
                        let mut parts = args.split_whitespace();
                        let r = parts.next();
                        let p = parts.next();
                        (r, p)
                    } else {
                        (None, Some(args))
                    };

                    match memory.export_trajectory_json(&chat_id, run_id_opt) {
                        Ok(json) => {
                            let default_path = format!("trajectory-{}.json", chrono::Local::now().format("%Y%m%d%H%M%S"));
                            let dest_path = path_opt.unwrap_or(&default_path);
                            match std::fs::write(dest_path, &json) {
                                Ok(_) => println!("{MINT}Exported SWE-bench trajectory to {dest_path}{RESET}\n"),
                                Err(err) => println!("{ERROR}Failed to write trajectory to {dest_path}:{RESET} {err}\n"),
                            }
                        }
                        Err(e) => println!("{ERROR}Failed to export trajectory:{RESET} {e}\n"),
                    }
                }
                _ => {
                    match memory.export_trajectory_json(&chat_id, None) {
                        Ok(json) => {
                            if let Ok(run) = mint_core::orchestration::trajectory_schema::StandardTrajectoryRun::from_json(&json) {
                                println!("\n{BLUE}Execution Trajectory (v{}){RESET}", run.schema_version);
                                println!("  {DIM}Run ID:{RESET} {}", run.run_id);
                                println!("  {DIM}Task:{RESET} {}", run.task);
                                println!("  {DIM}Model:{RESET} {} ({})", run.model, run.provider);
                                println!("  {DIM}Outcome:{RESET} {}", run.outcome);
                                println!("  {DIM}Metrics:{RESET} {} steps | {} tokens | {:.1}s", run.total_steps, run.total_tokens, run.duration_secs);
                                if !run.trajectory.is_empty() {
                                    println!("\n  {BLUE}Step Timeline:{RESET}");
                                    for s in &run.trajectory {
                                        let status_color = if s.status == "success" { MINT } else { ERROR };
                                        println!("    {DIM}Step {:>2}:{RESET} {:<15} {status_color}{:<10}{RESET} ({}ms)", s.step, s.action, s.status, s.duration_ms);
                                    }
                                }
                                println!("\n{DIM}Use '/trajectory export [path.json]' to save SWE-bench JSON.{RESET}\n");
                            } else {
                                println!("{DIM}Trajectory JSON ({} bytes). Use '/trajectory export' to save.{RESET}\n", json.len());
                            }
                        }
                        Err(e) => println!("{DIM}No recorded trajectory for this session:{RESET} {e}\n"),
                    }
                }
            }
            Some(SlashResult::Handled)
        }

        "/cron" => {
            let cron_jobs = match mint_core::CronStore::open_default() {
                Ok(store) => store,
                Err(e) => {
                    println!("{ERROR}Cron error:{RESET} {e}\n");
                    return Some(SlashResult::Handled);
                }
            };
            let (subcmd, args) = rest
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((rest, ""));
            match subcmd {
                "list" | "" => match cron_jobs.list() {
                    Ok(jobs) => {
                        if jobs.is_empty() {
                            println!("{DIM}No cron jobs.{RESET}\n");
                        } else {
                            println!("\n{BLUE}Cron jobs:{RESET}");
                            for job in &jobs {
                                let status = if job.enabled {
                                    format!("{MINT}on{RESET}")
                                } else {
                                    format!("{DIM}off{RESET}")
                                };
                                println!(
                                    "  [{}] {} {DIM}({}){RESET} next: {} {DIM}last: {}{RESET}",
                                    job.id,
                                    job.name,
                                    status,
                                    format_local_time(&job.next_run),
                                    job.last_status.as_deref().unwrap_or("never run")
                                );
                            }
                            println!();
                        }
                    }
                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                },
                "add" if args.trim().is_empty() => {
                    match crate::cron_wizard::run_add_wizard(&cron_jobs, &session.current_dir) {
                        Ok(job) => println!(
                            "\n{DIM}Created cron job {} — next run: {}{RESET}\n",
                            job.id,
                            format_local_time(&job.next_run)
                        ),
                        Err(e) => println!("\n{ERROR}Error:{RESET} {e}\n"),
                    }
                }
                "add" => {
                    // A trailing 4th `|`-separated segment is an optional IANA
                    // timezone name for `schedule` (see `mint cron add
                    // --timezone`) — its presence is judged purely by pipe
                    // count, so `task` can still contain literal `|`
                    // characters as long as no timezone is given.
                    let fields: Vec<&str> = args.splitn(4, '|').map(str::trim).collect();
                    let (name, schedule, task, timezone) = match fields.as_slice() {
                        [name, schedule, task] => (*name, *schedule, *task, None),
                        [name, schedule, task, tz] => (*name, *schedule, *task, Some(*tz)),
                        _ => {
                            println!(
                                "{WARN}/cron add <name> | <schedule> | <task> | [timezone]{RESET}\n{DIM}e.g. /cron add stock report | 0 8 * * * | fetch today's stock prices and summarize{RESET}\n{DIM}e.g. with a local time: /cron add stock report | 0 8 * * * | fetch today's stock prices and summarize | Asia/Bangkok{RESET}\n"
                            );
                            return Some(SlashResult::Handled);
                        }
                    };
                    if name.is_empty() || task.is_empty() {
                        println!(
                            "{WARN}/cron add <name> | <schedule> | <task> | [timezone]{RESET}\n"
                        );
                        return Some(SlashResult::Handled);
                    }
                    let schedule = match timezone {
                        Some(tz) if !tz.is_empty() => {
                            match mint_core::localize_schedule(schedule, tz, chrono::Utc::now()) {
                                Ok(utc_schedule) => utc_schedule,
                                Err(e) => {
                                    println!("{ERROR}Error:{RESET} {e}\n");
                                    return Some(SlashResult::Handled);
                                }
                            }
                        }
                        _ => schedule.to_string(),
                    };
                    match cron_jobs.add(name, schedule, task, session.current_dir.clone()) {
                        Ok(job) => println!(
                            "{DIM}Created cron job {} — next run: {}{RESET}\n",
                            job.id,
                            format_local_time(&job.next_run)
                        ),
                        Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                    }
                }
                "remove" => {
                    if args.is_empty() {
                        println!("{WARN}/cron remove <id>{RESET}\n");
                    } else {
                        match cron_jobs.remove(args) {
                            Ok(true) => println!("{DIM}Removed {args}.{RESET}\n"),
                            Ok(false) => println!("{WARN}No cron job with id {args}.{RESET}\n"),
                            Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                        }
                    }
                }
                "enable" | "disable" => {
                    if args.is_empty() {
                        println!("{WARN}/cron {subcmd} <id>{RESET}\n");
                    } else {
                        match cron_jobs.set_enabled(args, subcmd == "enable") {
                            Ok(Some(_)) => println!("{DIM}{subcmd}d {args}.{RESET}\n"),
                            Ok(None) => println!("{WARN}No cron job with id {args}.{RESET}\n"),
                            Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                        }
                    }
                }
                _ => println!(
                    "{WARN}/cron usage: list | add <name> | <schedule> | <task> | [timezone] | remove <id> | enable <id> | disable <id>{RESET}\n{DIM}For run-now, use `mint cron run-now <id>` in a terminal.{RESET}\n"
                ),
            }
            Some(SlashResult::Handled)
        }

        "/link" => {
            let (subcmd, args) = rest
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((rest, ""));
            match subcmd {
                "list" | "" => match mint_core::list_linked_folders() {
                    Ok(folders) => {
                        if folders.is_empty() {
                            println!("{DIM}No linked folders.{RESET}\n");
                        } else {
                            println!("\n{BLUE}Linked folders:{RESET}");
                            for folder in folders.values() {
                                println!(
                                    "  {} → {} {DIM}{}{RESET}",
                                    folder.name,
                                    folder.path.display(),
                                    folder.description.as_deref().unwrap_or("")
                                );
                            }
                            println!();
                        }
                    }
                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                },
                "add" => {
                    let fields: Vec<&str> = args.splitn(3, '|').map(str::trim).collect();
                    match fields.as_slice() {
                        [name, path] | [name, path, ""] if !name.is_empty() && !path.is_empty() => {
                            match mint_core::add_linked_folder(name, Path::new(path), None) {
                                Ok(()) => println!("{DIM}Linked folder: {name}{RESET}\n"),
                                Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                            }
                        }
                        [name, path, description] if !name.is_empty() && !path.is_empty() => {
                            match mint_core::add_linked_folder(
                                name,
                                Path::new(path),
                                Some(description.to_string()),
                            ) {
                                Ok(()) => println!("{DIM}Linked folder: {name}{RESET}\n"),
                                Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                            }
                        }
                        _ => println!(
                            "{WARN}/link add <name> | <path> | <description>{RESET}\n{DIM}e.g. /link add Food | ~/notes/food | restaurant reviews and recipes{RESET}\n"
                        ),
                    }
                }
                "remove" => {
                    if args.is_empty() {
                        println!("{WARN}/link remove <name>{RESET}\n");
                    } else {
                        match mint_core::remove_linked_folder(args) {
                            Ok(true) => println!("{DIM}Removed {args}.{RESET}\n"),
                            Ok(false) => println!("{WARN}No linked folder named {args}.{RESET}\n"),
                            Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                        }
                    }
                }
                "refresh" => match mint_core::refresh_linked_folder(args) {
                    Ok(status) => println!("Indexed {} files in {args}.\n", status.indexed_files),
                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                },
                "notes" => match mint_core::list_linked_folder_notes(args) {
                    Ok(notes) => {
                        for note in notes {
                            println!("{} [{}] {}", note.created_at, note.status, note.path);
                        }
                    }
                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                },
                "save" => {
                    if let Some((name, content)) = args.split_once('|') {
                        match mint_core::save_linked_folder_note(name.trim(), content.trim()) {
                            Ok(note) if note.status == "saved" => {
                                println!("Saved note: {}", note.path)
                            }
                            Ok(note) => {
                                println!("{ERROR}{}{RESET}", note.error.unwrap_or_default())
                            }
                            Err(e) => println!("{ERROR}Error:{RESET} {e}"),
                        }
                    } else {
                        println!("{WARN}/link save <name> | <text>{RESET}");
                    }
                }
                _ => println!(
                    "{WARN}/link usage: list | add <name> | <path> | <description> | remove <name> | refresh <name> | notes <name> | save <name> | <text>{RESET}\n"
                ),
            }
            Some(SlashResult::Handled)
        }

        "/subagent" => {
            let (subcmd, args) = rest
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((rest, ""));
            match subcmd {
                "list" | "" => {
                    let subagents = mint_core::list_subagents(Some(&session.current_dir));
                    println!("\n{BLUE}Subagents:{RESET}");
                    for definition in &subagents {
                        let source = if definition.builtin {
                            "built-in".to_string()
                        } else if definition.source_path.contains(".agents/subagents") {
                            "workspace".to_string()
                        } else {
                            "global".to_string()
                        };
                        println!(
                            "  {} {DIM}({}){RESET} — {}",
                            definition.name, source, definition.description
                        );
                    }
                    println!();
                }
                "add" => match crate::subagent_wizard::run_add_wizard(Some(&session.current_dir)) {
                    Ok(definition) => {
                        println!("\n{DIM}Created subagent {}.{RESET}\n", definition.name)
                    }
                    Err(e) => println!("\n{ERROR}Error:{RESET} {e}\n"),
                },
                "remove" => {
                    if args.is_empty() {
                        println!("{WARN}/subagent remove <name>{RESET}\n");
                    } else {
                        match mint_core::find_subagent(args, Some(&session.current_dir)) {
                            Some(definition) if definition.builtin => println!(
                                "{WARN}Can't remove the built-in subagent {args}.{RESET}\n"
                            ),
                            Some(definition) => {
                                match mint_core::delete_subagent(&definition.source_path) {
                                    Ok(()) => println!("{DIM}Removed {args}.{RESET}\n"),
                                    Err(e) => println!("{ERROR}Error:{RESET} {e}\n"),
                                }
                            }
                            None => println!("{WARN}No subagent named {args}.{RESET}\n"),
                        }
                    }
                }
                _ => println!("{WARN}/subagent usage: list | add | remove <name>{RESET}\n"),
            }
            Some(SlashResult::Handled)
        }

        "/mcp" => {
            let (subcmd, args) = rest
                .split_once(char::is_whitespace)
                .map(|(c, a)| (c, a.trim()))
                .unwrap_or((rest, ""));
            handle_mcp_slash(session, ui, subcmd, args);
            Some(SlashResult::Handled)
        }

        "/stats" => {
            let provider = &session.config.ai_provider;
            let model = active_model(provider, &session.config);
            let interactions = MemoryStore::open_default()
                .and_then(|m| {
                    m.recent_interactions_for_chat(
                        &mint_core::scoped_chat_id(
                            CHAT_CLI_ID,
                            Some(&session.current_dir.to_string_lossy()),
                        ),
                        1000,
                    )
                })
                .map(|v| v.len())
                .unwrap_or(0);
            let mut out = Vec::new();
            out.push(format!(
                "\n{BLUE}─ Session Stats ─────────────────────────{RESET}"
            ));
            out.push(format!("  Provider : {MINT}{provider}{RESET}"));
            out.push(format!("  Model    : {model}"));
            out.push(format!(
                "  Workspace: {}",
                format_workspace_with_branch(&session.current_dir)
            ));
            out.push(format!(
                "  Fast mode: {}",
                if session.fast_mode { "on" } else { "off" }
            ));
            out.push(format!("  Memory   : {interactions} interactions"));
            if let Some(ref img_data) = session.pending_image {
                let count = img_data.split_whitespace().count();
                if count > 1 {
                    out.push(format!(
                        "  Images   : {WARN}{} images attached{RESET}",
                        count
                    ));
                } else {
                    out.push(format!("  Image    : {WARN}attached{RESET}"));
                }
            }
            ui.push_command_output(out.join("\n"));
            Some(SlashResult::Handled)
        }

        "/release-notes" | "/release_notes" | "/release-note" | "/release_note"
        | "/releasenotes" | "/releasenote" => {
            ui.push_release_notes(&mint_core::release_notes::text());
            Some(SlashResult::Handled)
        }

        "/exit" | "/quit" => Some(SlashResult::Exit),

        "/plugins" | "/plugin" => {
            let (plugin_name, prompt) = rest
                .split_once(char::is_whitespace)
                .map(|(p, r)| (p, r.trim()))
                .unwrap_or((rest, ""));

            if plugin_name.is_empty() {
                // Collect all plugins with their OAuth status
                use crossterm::{
                    event::{self, Event, KeyCode},
                    terminal::{disable_raw_mode, enable_raw_mode},
                };
                use mint_core::oauth::list_oauth_statuses;

                let oauth_statuses = list_oauth_statuses();

                // Build native plugin list with statuses
                struct PluginEntry {
                    name: String,
                    desc: String,
                    is_oauth: bool,
                    oauth_provider: String,
                    connected: bool,
                    account: Option<String>,
                }

                let mut entries: Vec<PluginEntry> = mint_core::native_plugins()
                    .iter()
                    .map(|p| {
                        // Try to find matching OAuth status
                        let (connected, account) = if !p.oauth_provider.is_empty() {
                            if let Some(st) = oauth_statuses
                                .iter()
                                .find(|s| s.provider == p.oauth_provider)
                            {
                                (st.connected, st.account_email.clone())
                            } else {
                                (false, None)
                            }
                        } else {
                            (false, None)
                        };
                        PluginEntry {
                            name: p.name.to_string(),
                            desc: p.description.to_string(),
                            is_oauth: !p.oauth_provider.is_empty(),
                            oauth_provider: p.oauth_provider.to_string(),
                            connected,
                            account,
                        }
                    })
                    .collect();

                // Add custom skills as non-OAuth entries
                let mut custom_entries: Vec<PluginEntry> = Vec::new();
                if let Ok(memory) = MemoryStore::open_default() {
                    if let Ok(skills) = memory.learned_skills(100) {
                        for s in &skills {
                            custom_entries.push(PluginEntry {
                                name: s.name.clone(),
                                desc: format!("Custom skill • {}", s.source_path),
                                is_oauth: false,
                                oauth_provider: String::new(),
                                connected: false,
                                account: None,
                            });
                        }
                    }
                }

                // Flatten into display structs
                #[allow(dead_code)]
                struct PE {
                    name: String,
                    desc: String,
                    is_oauth: bool,
                    oauth_provider: String,
                    connected: bool,
                    account: Option<String>,
                    is_custom: bool,
                }
                let display: Vec<PE> = entries
                    .drain(..)
                    .map(|e| PE {
                        is_custom: false,
                        name: e.name,
                        desc: e.desc,
                        is_oauth: e.is_oauth,
                        oauth_provider: e.oauth_provider,
                        connected: e.connected,
                        account: e.account,
                    })
                    .chain(custom_entries.drain(..).map(|e| PE {
                        is_custom: true,
                        name: e.name,
                        desc: e.desc,
                        is_oauth: e.is_oauth,
                        oauth_provider: e.oauth_provider,
                        connected: e.connected,
                        account: e.account,
                    }))
                    .collect();

                // Print header + list (separator printed inside draw_list so line count stays accurate)

                // Simple interactive list
                let mut cursor = 0usize;
                let total = display.len();
                if total == 0 {
                    println!("{MINT}  Available Plugins & Skills{RESET}");
                    println!("{BLUE}────────────────────────────────────────────{RESET}");
                    println!("  {DIM}(No plugins found.){RESET}\n");
                    return Some(SlashResult::Handled);
                }

                // Truncate helper to ensure line items don't wrap and break terminal line counts
                fn truncate_str(s: &str, max_len: usize) -> String {
                    if s.chars().count() > max_len {
                        let end: String = s.chars().take(max_len.saturating_sub(3)).collect();
                        format!("{end}...")
                    } else {
                        s.to_string()
                    }
                }

                // Count exact terminal lines printed by draw_list
                fn count_menu_lines(display: &[PE]) -> usize {
                    display.len() // one line per item only
                }

                // Draw list — same clean style as /models (❯ selected, dimmed others, no section headers)
                let draw_list = |cur: usize| {
                    for (i, e) in display.iter().enumerate() {
                        let plain_status = if e.connected {
                            format!(
                                "● {}",
                                truncate_str(e.account.as_deref().unwrap_or("yes"), 18)
                            )
                        } else if e.is_oauth {
                            "○ Not Connected".to_string()
                        } else {
                            "■ Active".to_string()
                        };
                        let short_desc = truncate_str(&e.desc, 38);
                        if i == cur {
                            let status_colored = if e.connected {
                                format!("\x1b[32m{:<22}\x1b[0m", plain_status)
                            } else if e.is_oauth {
                                format!("{DIM}{:<22}{RESET}", plain_status)
                            } else {
                                format!("{ANSI_BLUE}{:<22}\x1b[0m", plain_status)
                            };
                            println!(
                                "  {BLUE}❯ {:<18}{RESET}{}  {DIM}{short_desc}{RESET}",
                                e.name, status_colored
                            );
                        } else {
                            println!(
                                "    {DIM}{:<18}  {:<22}  {short_desc}{RESET}",
                                e.name, plain_status
                            );
                        }
                    }
                };

                let total_lines = count_menu_lines(&display);
                // Title pinned above list — printed once, not cleared on redraw (matches /models style)
                println!(
                    "  {BLUE}Plugins & Integrations (↑/↓ navigate, Enter: manage, q: exit):{RESET}"
                );
                draw_list(cursor);
                let _ = enable_raw_mode();

                let selected_idx = loop {
                    match event::poll(std::time::Duration::from_millis(100)) {
                        Ok(true) => {
                            if let Ok(Event::Key(key_event)) = event::read() {
                                if key_event.kind == event::KeyEventKind::Press {
                                    let is_ctrl_c = matches!(key_event.code, KeyCode::Char('c'))
                                        && key_event
                                            .modifiers
                                            .contains(crossterm::event::KeyModifiers::CONTROL);
                                    if is_ctrl_c
                                        || matches!(
                                            key_event.code,
                                            KeyCode::Char('q') | KeyCode::Esc
                                        )
                                    {
                                        let _ = disable_raw_mode();
                                        break None;
                                    }
                                    match key_event.code {
                                        KeyCode::Up => {
                                            if cursor > 0 {
                                                cursor -= 1;
                                            } else {
                                                cursor = total - 1;
                                            }
                                            let _ = disable_raw_mode();
                                            print!("\x1b[{}A\x1b[0J", total_lines);
                                            let _ = std::io::Write::flush(&mut std::io::stdout());
                                            draw_list(cursor);
                                            let _ = enable_raw_mode();
                                        }
                                        KeyCode::Down => {
                                            if cursor < total - 1 {
                                                cursor += 1;
                                            } else {
                                                cursor = 0;
                                            }
                                            let _ = disable_raw_mode();
                                            print!("\x1b[{}A\x1b[0J", total_lines);
                                            let _ = std::io::Write::flush(&mut std::io::stdout());
                                            draw_list(cursor);
                                            let _ = enable_raw_mode();
                                        }
                                        KeyCode::Enter => {
                                            let _ = disable_raw_mode();
                                            break Some(cursor);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        Ok(false) => {}
                        Err(_) => {
                            let _ = disable_raw_mode();
                            break None;
                        }
                    }
                };

                if let Some(idx) = selected_idx {
                    let selected = &display[idx];
                    println!();
                    if selected.is_custom {
                        println!("{BLUE}📄 Custom Skill: {}\x1b[0m", selected.name);
                        println!("{DIM}  Source: {}{RESET}", selected.desc);
                    } else {
                        println!("{DIM}  {}{RESET}\n", selected.desc);
                        let enabled =
                            mint_core::native_plugin_enabled(&session.config, &selected.name);
                        let toggle = if enabled {
                            "Disable plugin"
                        } else {
                            "Enable plugin"
                        };
                        let mut actions = vec![toggle.to_string()];
                        if selected.is_oauth {
                            actions.push(if selected.connected {
                                "Disconnect (OAuth)".to_string()
                            } else {
                                "Sign in (OAuth)".to_string()
                            });
                            actions.push("Configure credentials".to_string());
                        }
                        actions.push("Back".to_string());

                        match prompt_interactive_select(
                            &format!("Plugin: {}", selected.name),
                            &actions,
                            &actions[0],
                        ) {
                            Ok(Some(choice)) if choice.as_str() == toggle => {
                                match crate::plugins_cli::set_native_plugin_enabled(
                                    &selected.name,
                                    !enabled,
                                ) {
                                    Ok(()) => {
                                        println!(
                                            "{MINT}{} '{}'.{RESET}",
                                            if enabled { "Disabled" } else { "Enabled" },
                                            selected.name
                                        );
                                        reload_session_config(session);
                                    }
                                    Err(e) => println!("{ERROR}Plugin error:{RESET} {e}"),
                                }
                            }
                            Ok(Some(choice)) if choice.starts_with("Sign in") => {
                                println!("{DIM}  Opening browser for authorization...{RESET}\n");
                                crate::plugins_cli::login_plugin_oauth_public(
                                    &selected.oauth_provider,
                                )
                                .await;
                            }
                            Ok(Some(choice)) if choice.starts_with("Disconnect") => {
                                if let Err(e) = crate::plugins_cli::logout_plugin_oauth_public(
                                    &selected.oauth_provider,
                                ) {
                                    println!("{ERROR}{e}{RESET}");
                                }
                            }
                            Ok(Some(choice)) if choice == "Configure credentials" => {
                                let key = if selected.name == "google_calendar" {
                                    "calendar"
                                } else {
                                    selected.name.as_str()
                                };
                                let _ = crate::plugins_cli::configure_plugin_fields_public(key);
                                reload_session_config(session);
                            }
                            _ => {}
                        }
                    }
                    println!();
                }

                Some(SlashResult::Handled)
            } else if matches!(plugin_name, "enable" | "disable") {
                let target = prompt.trim();
                if target.is_empty() {
                    println!("{WARN}/plugin {plugin_name} usage:{RESET} <name>\n");
                } else if !mint_core::native_plugins().iter().any(|p| p.name == target) {
                    println!(
                        "{WARN}Unknown native plugin '{target}'.{RESET} Known: {}\n",
                        mint_core::native_plugins()
                            .iter()
                            .map(|p| p.name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                } else {
                    let enable = plugin_name == "enable";
                    match crate::plugins_cli::set_native_plugin_enabled(target, enable) {
                        Ok(()) => {
                            println!(
                                "{MINT}{} native plugin '{target}'.{RESET}\n",
                                if enable { "Enabled" } else { "Disabled" }
                            );
                            reload_session_config(session);
                        }
                        Err(e) => println!("{ERROR}Plugin error:{RESET} {e}\n"),
                    }
                }
                Some(SlashResult::Handled)
            } else {
                let agent_prompt = if prompt.is_empty() {
                    format!(
                        "Create a skill markdown file for the plugin '{}' at the path 'skills/{}.md' in the workspace. Write the appropriate instructions inside.",
                        plugin_name, plugin_name
                    )
                } else {
                    format!(
                        "Create a skill markdown file for the plugin '{}' at the path 'skills/{}.md' in the workspace based on these instructions: {}",
                        plugin_name, plugin_name, prompt
                    )
                };
                Some(SlashResult::ForwardToAgent(agent_prompt))
            }
        }

        "/code" => {
            if rest.is_empty() {
                println!("{WARN}/code requires a task description{RESET}\n");
                Some(SlashResult::Handled)
            } else {
                Some(SlashResult::ForwardToAgent(format!("[code] {rest}")))
            }
        }

        "/n8n" => {
            const N8N_URL: &str = "http://localhost:5678";
            let n8n_connected = crate::mcp::list()
                .map(|servers| servers.contains_key("n8n"))
                .unwrap_or(false);
            if rest.is_empty() {
                if !is_reachable("127.0.0.1", 5678) {
                    render_companion_status_panel();
                    return Some(SlashResult::Handled);
                }
                println!("{MINT}Opening n8n...{RESET}");
                println!("{DIM}{N8N_URL}{RESET}");
                if let Err(e) = crate::actions::open_system_handler(N8N_URL) {
                    println!("{ERROR}Couldn't open a browser automatically:{RESET} {e}");
                }
                if !n8n_connected {
                    println!(
                        "{DIM}Tip: 'n8n' isn't wired up as an MCP server yet, so /n8n <task> won't work until you enable MCP in n8n's Settings and connect it (full steps: docs/N8N_INTEGRATION.md){RESET}"
                    );
                }
                println!();
                Some(SlashResult::Handled)
            } else if !n8n_connected {
                render_companion_status_panel();
                Some(SlashResult::Handled)
            } else {
                Some(SlashResult::ForwardToAgent(format!(
                    "[n8n] Use the n8n MCP server's tools to accomplish this: {rest}"
                )))
            }
        }

        "/notebook" => {
            const SURFSENSE_URL: &str = "http://localhost:3929";
            let surfsense_connected = crate::mcp::list()
                .map(|servers| servers.contains_key("surfsense"))
                .unwrap_or(false);
            if rest.is_empty() {
                if !is_reachable("127.0.0.1", 3929) {
                    render_companion_status_panel();
                    return Some(SlashResult::Handled);
                }
                println!("{MINT}Opening SurfSense...{RESET}");
                println!("{DIM}{SURFSENSE_URL}{RESET}");
                if let Err(e) = crate::actions::open_system_handler(SURFSENSE_URL) {
                    println!("{ERROR}Couldn't open a browser automatically:{RESET} {e}");
                }
                if !surfsense_connected {
                    println!(
                        "{DIM}Tip: 'surfsense' isn't wired up as an MCP server yet, so /notebook <task> won't work until you run: mint mcp add surfsense uv --args --directory --args <path to your SurfSense clone>/surfsense_mcp --args run --args mcp_server --env SURFSENSE_API_KEY=<your key> (full steps: docs/SURFSENSE_INTEGRATION.md){RESET}"
                    );
                }
                println!();
                Some(SlashResult::Handled)
            } else if !surfsense_connected {
                render_companion_status_panel();
                Some(SlashResult::Handled)
            } else {
                Some(SlashResult::ForwardToAgent(format!(
                    "[notebook] Use the surfsense MCP server's tools to accomplish this: {rest}"
                )))
            }
        }

        "/voice" => {
            let sub = rest.trim().to_ascii_lowercase();
            if sub == "stop" || sub == "cancel" {
                let _ = crate::interactive::stop_cli_voice_recording();
                ui.push_notice("Voice recording stopped.");
                return Some(SlashResult::Handled);
            }
            if !super::is_cli_voice_recording()
                && let Err(err) = super::start_cli_voice_recording()
            {
                ui.push_notice(format!("Microphone error: {err}"));
                return Some(SlashResult::Handled);
            }
            let choices = vec![
                ChoiceItem::with_description(
                    "Transcribe & Send",
                    "Stop recording, transcribe speech, and send prompt to Mint",
                    "send",
                ),
                ChoiceItem::with_description("Cancel", "Discard current voice recording", "cancel"),
            ];
            match ui.prompt_choice(
                "🎙 Recording Voice",
                "Speak into your microphone, then select an action:",
                &choices,
            ) {
                Ok(Some(0)) => {
                    let wav_bytes = match crate::interactive::stop_cli_voice_recording() {
                        Ok(Some(bytes)) => bytes,
                        Ok(None) => {
                            ui.push_notice("No active voice recording found.");
                            return Some(SlashResult::Handled);
                        }
                        Err(err) => {
                            ui.push_notice(format!("Voice recording error: {err}"));
                            return Some(SlashResult::Handled);
                        }
                    };
                    ui.push_notice("Transcribing voice recording…");
                    match mint_core::mic_transcribe::transcribe_recording(
                        &session.config,
                        wav_bytes,
                    )
                    .await
                    {
                        Ok(text) if !text.trim().is_empty() => {
                            let cleaned = text.trim().to_string();
                            ui.push_notice(format!("🎙 Heard: {cleaned}"));
                            Some(SlashResult::ForwardToAgent(cleaned))
                        }
                        Ok(_) => {
                            ui.push_notice("No speech detected in voice recording.");
                            Some(SlashResult::Handled)
                        }
                        Err(err) => {
                            ui.push_notice(format!("Voice transcription failed: {err}"));
                            Some(SlashResult::Handled)
                        }
                    }
                }
                _ => {
                    let _ = crate::interactive::stop_cli_voice_recording();
                    ui.push_notice("Voice recording cancelled.");
                    Some(SlashResult::Handled)
                }
            }
        }

        _ => {
            // Unknown slash command — treat as normal message to the agent
            None
        }
    }
}
