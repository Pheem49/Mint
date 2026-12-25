//! Interactive `/co-op` slash command workflow for Full-Screen TUI and Classic CLI.

use mint_core::coop::{
    CoopAgent, CoopAgentDraft, CoopRoom, CoopRoomDraft, CoopRoomKind, CoopRoutingMode,
    CoopSenderKind, CoopStore, config_for_agent, default_read_only_tools, provider_identity,
};

use super::*;
use crate::interactive::chat_tui::{CoopMemberBadge, CoopViewContext, format_coop_speaker_header};

fn format_effort_label(effort: &str) -> &'static str {
    match effort
        .trim()
        .to_ascii_lowercase()
        .replace('-', "_")
        .as_str()
    {
        "low" => "Low",
        "high" => "High",
        "extra_high" | "extra" => "Extra High",
        _ => "Medium",
    }
}

fn format_agent_model_summary(config: &mint_core::MintConfig, agent: &CoopAgent) -> String {
    let eff = config_for_agent(config, agent);
    let provider_label = mint_core::slash::models::provider_display_name(&eff, &eff.ai_provider);
    let model = eff.active_model().trim();
    let short_model = model.rsplit('/').next().unwrap_or(model);
    let (thinking_on, effort) = eff.resolved_thinking();
    let display_model = if short_model.is_empty() {
        provider_label.as_str()
    } else {
        short_model
    };
    if thinking_on && !short_model.is_empty() {
        format!(
            "{display_model} ({provider_label} · {})",
            format_effort_label(effort)
        )
    } else if !short_model.is_empty() {
        format!("{display_model} ({provider_label})")
    } else {
        provider_label
    }
}

fn format_workspace_badge(room: &CoopRoom, fallback_dir: &std::path::Path) -> String {
    let ws_path = room
        .workspace_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(std::path::Path::new)
        .unwrap_or(fallback_dir);
    crate::interactive::format::format_workspace_with_branch(ws_path)
}

pub(super) fn format_coop_banner(
    room: &CoopRoom,
    member_count: usize,
    fallback_dir: &std::path::Path,
) -> String {
    let ws = format_workspace_badge(room, fallback_dir);
    if room.kind == CoopRoomKind::Dm {
        format!(
            "DM {} ({}) · {} · /co-op switch · /co-op leave",
            room.name, room.topic, ws
        )
    } else {
        let mode = match room.routing_mode {
            CoopRoutingMode::Lead => "Lead",
            CoopRoutingMode::Broadcast => "Broadcast",
        };
        format!(
            "#{} · {} · {} · {} agents · @handle or @all · /co-op switch · /co-op leave",
            room.name, ws, mode, member_count
        )
    }
}

fn build_coop_view_context(
    config: &mint_core::MintConfig,
    room: &CoopRoom,
    session_title: &str,
    room_members: &[&CoopAgent],
    fallback_dir: &std::path::Path,
) -> CoopViewContext {
    let is_dm = room.kind == CoopRoomKind::Dm;
    let routing_mode = if is_dm {
        "DM".to_string()
    } else {
        match room.routing_mode {
            CoopRoutingMode::Lead => "Lead-led".to_string(),
            CoopRoutingMode::Broadcast => "Broadcast".to_string(),
        }
    };
    let workspace_label = format_workspace_badge(room, fallback_dir);
    let members = room_members
        .iter()
        .map(|a| {
            let eff = config_for_agent(config, a);
            let model_raw = eff.active_model().trim();
            let short_model = model_raw.rsplit('/').next().unwrap_or(model_raw);
            let model_display = if short_model.is_empty() {
                mint_core::slash::models::provider_display_name(&eff, &eff.ai_provider)
            } else {
                short_model.to_string()
            };
            let (thinking_on, effort_raw) = eff.resolved_thinking();
            let effort = if thinking_on && !short_model.is_empty() {
                Some(format_effort_label(effort_raw).to_string())
            } else {
                None
            };
            let is_lead = !is_dm
                && room
                    .lead_agent_id
                    .as_deref()
                    .is_some_and(|lead_id| lead_id == a.id);
            CoopMemberBadge {
                handle: a.handle.clone(),
                name: a.name.clone(),
                role: a.role.clone(),
                provider: eff.ai_provider.clone(),
                model: model_display,
                effort,
                color_hex: a.color.clone(),
                is_lead,
            }
        })
        .collect();

    CoopViewContext {
        room_name: room.name.clone(),
        session_title: session_title.to_string(),
        is_dm,
        routing_mode,
        workspace_label,
        members,
    }
}

fn enter_coop_room(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    room: &CoopRoom,
) {
    enter_coop_room_session(session, ui, store, room, None);
}

fn enter_coop_room_session(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    room: &CoopRoom,
    explicit_session_id: Option<&str>,
) {
    let same_room = session.active_coop_room.as_deref() == Some(room.id.as_str());
    let candidate_sid = explicit_session_id.map(str::to_string).or_else(|| {
        if same_room {
            session.active_coop_session.clone()
        } else {
            None
        }
    });
    let active_sess = candidate_sid
        .as_deref()
        .and_then(|sid| store.get_session(sid).ok().flatten())
        .filter(|s| s.room_id == room.id)
        .or_else(|| store.ensure_default_session(&room.id).ok());

    let (session_id_opt, session_title) = match active_sess {
        Some(s) => (Some(s.id), s.title),
        None => (None, "New session".to_string()),
    };

    session.active_coop_room = Some(room.id.clone());
    session.active_coop_session = session_id_opt.clone();

    let agents = store.list_agents().unwrap_or_default();
    let room_members: Vec<&CoopAgent> = room
        .member_agent_ids
        .iter()
        .filter_map(|id| agents.iter().find(|a| &a.id == id))
        .collect();

    let banner = format_coop_banner(room, room_members.len(), &session.current_dir);
    ui.set_coop_banner(Some(banner));
    ui.set_coop_context(Some(build_coop_view_context(
        &session.config,
        room,
        &session_title,
        &room_members,
        &session.current_dir,
    )));
    ui.clear_transcript();

    if room.kind == CoopRoomKind::Channel {
        let mut mentions = vec![(
            "@all".to_string(),
            format!("Ask all {} teammates in #{}", room_members.len(), room.name),
        )];
        for a in &room_members {
            let model_info = format_agent_model_summary(&session.config, a);
            mentions.push((
                format!("@{}", a.handle),
                format!("{} · {} · {}", a.name, a.role, model_info),
            ));
        }
        ui.set_coop_mentions(mentions);

        let mode_str = match room.routing_mode {
            CoopRoutingMode::Lead => "Lead-led",
            CoopRoutingMode::Broadcast => "Broadcast",
        };
        ui.push_notice(format!(
            "Co-op #{} · {} ({mode_str}) · Tag @handle/@all, click a teammate, or run /co-op sessions / new-session.",
            room.name, session_title
        ));
    } else {
        ui.set_coop_mentions(Vec::new());
        let dm_model_detail = room_members
            .first()
            .map(|a| format!(" · {}", format_agent_model_summary(&session.config, a)))
            .unwrap_or_default();
        ui.push_notice(format!(
            "Co-op DM with {} · {} ({}{}). Run /co-op sessions, /co-op new-session, or /co-op leave.",
            room.name, session_title, room.topic, dm_model_detail
        ));
    }

    if let Ok(messages) = store.list_messages_for_session(&room.id, session_id_opt.as_deref(), 24) {
        for msg in messages {
            match msg.sender_kind {
                CoopSenderKind::User => {
                    ui.push_command_output(format!("You › {}", msg.content));
                }
                CoopSenderKind::Agent => {
                    let name = msg.agent_name.as_deref().unwrap_or("Agent");
                    let role = msg.agent_role.as_deref().unwrap_or("Agent");
                    let header =
                        format_coop_speaker_header(name, role, msg.model.as_deref().unwrap_or(""));
                    let color = msg.agent_color.as_deref().unwrap_or("#10b981");
                    ui.push_coop_message(&header, color, &msg.content);
                }
                CoopSenderKind::System => {
                    ui.push_notice(msg.content);
                }
            }
        }
    }
}

fn leave_coop_mode(session: &mut InteractiveSession, ui: &mut dyn CommandUi) {
    session.active_coop_room = None;
    session.active_coop_session = None;
    ui.set_coop_banner(None);
    ui.set_coop_context(None);
    ui.set_coop_mentions(Vec::new());
    ui.reload_transcript(&session.chat_id, &session.current_dir);
    ui.push_notice("Left Co-op mode — back to standard Mint Chat.");
}

fn handle_create_session(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    room: &CoopRoom,
    title: Option<&str>,
) {
    match store.create_session(&room.id, title) {
        Ok(created) => {
            enter_coop_room_session(session, ui, store, room, Some(&created.id));
            ui.push_notice(format!(
                "Started fresh Co-op session \"{}\" in {} — clean context ready.",
                created.title,
                if room.kind == CoopRoomKind::Dm {
                    room.name.clone()
                } else {
                    format!("#{}", room.name)
                }
            ));
        }
        Err(err) => ui.push_notice(format!("Failed to create Co-op session: {err}")),
    }
}

fn handle_manage_sessions(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    room: &CoopRoom,
) {
    let _ = store.ensure_default_session(&room.id);
    let sessions = store.list_sessions(&room.id).unwrap_or_default();
    let active_sid = session.active_coop_session.as_deref();

    enum SessionPick {
        CreateNew,
        SwitchTo(String),
        RenameCurrent(String, String),
        DeleteOne,
    }

    let mut choices = vec![ChoiceItem::new(
        "+ New Session (Fresh Context)",
        "Start a clean session in this room without carrying over prior task context",
    )];
    let mut actions = vec![SessionPick::CreateNew];

    let mut current_for_rename: Option<(String, String)> = None;
    for s in &sessions {
        let is_active = active_sid == Some(s.id.as_str());
        if is_active {
            current_for_rename = Some((s.id.clone(), s.title.clone()));
        }
        let active_tag = if is_active { " (active)" } else { "" };
        let desc = if s.message_count == 0 {
            "Fresh context · 0 messages".to_string()
        } else if let Some(ref preview) = s.last_message_preview {
            format!("{} msgs · {}", s.message_count, preview)
        } else {
            format!("{} msgs", s.message_count)
        };
        choices.push(ChoiceItem::new(format!("{}{active_tag}", s.title), desc));
        actions.push(SessionPick::SwitchTo(s.id.clone()));
    }

    if let Some((sid, cur_title)) = current_for_rename {
        choices.push(ChoiceItem::new(
            "Rename Current Session",
            format!("Rename \"{cur_title}\""),
        ));
        actions.push(SessionPick::RenameCurrent(sid, cur_title));
    }
    if !sessions.is_empty() {
        choices.push(ChoiceItem::new(
            "Delete a Session",
            "Permanently delete a session and its messages from this room",
        ));
        actions.push(SessionPick::DeleteOne);
    }

    let room_label = if room.kind == CoopRoomKind::Dm {
        format!("DM {}", room.name)
    } else {
        format!("#{}", room.name)
    };
    let Ok(Some(idx)) = ui.prompt_choice(
        &format!("Sessions in {room_label}"),
        "Resume a previous session or start a fresh context:",
        &choices,
    ) else {
        return;
    };

    match actions.into_iter().nth(idx) {
        Some(SessionPick::CreateNew) => handle_create_session(session, ui, store, room, None),
        Some(SessionPick::SwitchTo(sid)) => {
            enter_coop_room_session(session, ui, store, room, Some(&sid));
        }
        Some(SessionPick::RenameCurrent(sid, cur_title)) => {
            if let Ok(Some(next_title)) =
                ui.prompt_text("Rename Session", "New session title", Some(&cur_title))
            {
                match store.rename_session(&sid, &next_title) {
                    Ok(updated) => {
                        enter_coop_room_session(session, ui, store, room, Some(&updated.id));
                        ui.push_notice(format!("Renamed session to \"{}\".", updated.title));
                    }
                    Err(err) => ui.push_notice(format!("Failed to rename session: {err}")),
                }
            }
        }
        Some(SessionPick::DeleteOne) => {
            let del_choices: Vec<ChoiceItem> = sessions
                .iter()
                .map(|s| {
                    let active_tag = if active_sid == Some(s.id.as_str()) {
                        " (active)"
                    } else {
                        ""
                    };
                    ChoiceItem::new(
                        format!("{}{active_tag}", s.title),
                        format!("{} msgs", s.message_count),
                    )
                })
                .collect();
            let Ok(Some(pick_idx)) = ui.prompt_choice(
                "Delete Session",
                "Select a session to permanently delete:",
                &del_choices,
            ) else {
                return;
            };
            if let Some(target) = sessions.get(pick_idx)
                && ui
                    .prompt_confirm(&format!("Delete session \"{}\"?", target.title), false)
                    .unwrap_or(false)
            {
                match store.delete_session(&target.id) {
                    Ok(_) => {
                        if session.active_coop_session.as_deref() == Some(target.id.as_str()) {
                            session.active_coop_session = None;
                        }
                        enter_coop_room(session, ui, store, room);
                        ui.push_notice(format!("Deleted session \"{}\".", target.title));
                    }
                    Err(err) => ui.push_notice(format!("Failed to delete session: {err}")),
                }
            }
        }
        None => {}
    }
}

async fn prompt_agent_provider_and_model(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    title: &str,
    initial_provider: Option<&str>,
    initial_model: Option<&str>,
) -> Option<(Option<String>, Option<String>)> {
    // Full-Screen TUI: open the native Mint `/models` bottom drawer (provider tabs,
    // global search, Thinking Effort pills Off/Low/Med/High/XHigh, auth switch, refresh,
    // and full mouse interaction) without overwriting Mint's global active chat model.
    if let Ok(Some(picked)) =
        ui.pick_model_popup(&mut session.config, title, initial_provider, initial_model)
    {
        return picked.map(|sel| (Some(sel.provider), Some(sel.model)));
    }

    let default_provider_label = mint_core::slash::models::provider_display_name(
        &session.config,
        &session.config.ai_provider,
    );
    let default_model = session.config.active_model();
    let default_desc = if default_model.is_empty() {
        format!("Follows Mint active provider ({default_provider_label})")
    } else {
        format!("Follows Mint active model ({default_provider_label} · {default_model})")
    };

    let mut provider_options: Vec<(String, String, String)> = vec![
        (
            String::new(),
            "Follow Mint Active Model".into(),
            default_desc,
        ),
        (
            "gemini".into(),
            mint_core::slash::models::provider_display_name(&session.config, "gemini"),
            "gemini".into(),
        ),
        (
            "anthropic".into(),
            mint_core::slash::models::provider_display_name(&session.config, "anthropic"),
            "anthropic".into(),
        ),
        (
            "openai".into(),
            mint_core::slash::models::provider_display_name(&session.config, "openai"),
            "openai".into(),
        ),
        (
            "opencode".into(),
            mint_core::slash::models::provider_display_name(&session.config, "opencode"),
            "opencode".into(),
        ),
        (
            "openrouter".into(),
            "OpenRouter".into(),
            "openrouter".into(),
        ),
        ("deepseek".into(), "DeepSeek".into(), "deepseek".into()),
        (
            "huggingface".into(),
            "Hugging Face".into(),
            "huggingface".into(),
        ),
        ("ollama".into(), "Ollama".into(), "ollama".into()),
        (
            "local_openai".into(),
            "LM Studio / Local".into(),
            "local_openai".into(),
        ),
    ];
    for cp in &session.config.custom_providers {
        let pid = format!("custom:{}", cp.id);
        let label = if cp.display_name.trim().is_empty() {
            cp.id.clone()
        } else {
            cp.display_name.clone()
        };
        provider_options.push((pid.clone(), format!("{label} (Custom)"), pid));
    }

    let choices: Vec<ChoiceItem> = provider_options
        .iter()
        .map(|(id, label, desc)| {
            let marker = if initial_provider.unwrap_or("") == id.as_str() {
                " (current)"
            } else {
                ""
            };
            ChoiceItem::new(format!("{label}{marker}"), desc.clone())
        })
        .collect();
    let provider = match ui.prompt_choice(
        "Agent Provider",
        "Choose provider for this teammate (Esc cancels):",
        &choices,
    ) {
        Ok(Some(idx)) => {
            let id = &provider_options[idx].0;
            if id.is_empty() {
                None
            } else {
                Some(id.clone())
            }
        }
        _ => return None,
    };

    let same_provider = provider.as_deref() == initial_provider;
    let initial_model_for_provider = if same_provider { initial_model } else { None };

    let model = if let Some(ref pid) = provider {
        ui.set_status(vec![format!(
            "Fetching available models for {}...",
            mint_core::slash::models::provider_display_name(&session.config, pid)
        )]);
        let discovered =
            mint_core::slash::models::model_options_for_provider_async(&session.config, pid).await;
        ui.clear_status();
        if !discovered.is_empty() {
            let mut model_choices: Vec<ChoiceItem> = discovered
                .iter()
                .map(|m| {
                    let marker = if initial_model_for_provider == Some(m.as_str()) {
                        " (current)"
                    } else {
                        ""
                    };
                    let (thinking_on, effort) = (
                        session.config.resolved_thinking_enabled_for_model(pid, m),
                        session.config.resolved_thinking_effort_for_model(m),
                    );
                    let detail = if thinking_on {
                        format!("Thinking · {}", format_effort_label(effort))
                    } else {
                        mint_core::slash::models::provider_display_name(&session.config, pid)
                    };
                    ChoiceItem::new(format!("{m}{marker}"), detail)
                })
                .collect();
            model_choices.push(ChoiceItem::new(
                "Enter custom model ID…",
                "Type a model ID manually",
            ));

            match ui.prompt_choice(
                &format!(
                    "Select Model ({})",
                    mint_core::slash::models::provider_display_name(&session.config, pid)
                ),
                "Pick a model for this teammate (Esc cancels):",
                &model_choices,
            ) {
                Ok(Some(idx)) if idx < discovered.len() => Some(discovered[idx].clone()),
                Ok(Some(_)) => match ui.prompt_text(
                    "Agent Model Override",
                    "Model ID (leave blank for provider default)",
                    initial_model_for_provider,
                ) {
                    Ok(Some(s)) => {
                        let trimmed = s.trim();
                        if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed.to_string())
                        }
                    }
                    _ => return None,
                },
                _ => return None,
            }
        } else {
            match ui.prompt_text(
                "Agent Model Override",
                "Model ID (leave blank for provider default)",
                initial_model_for_provider,
            ) {
                Ok(Some(s)) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    }
                }
                _ => return None,
            }
        }
    } else {
        None
    };

    Some((provider, model))
}

fn prompt_agent_tools(
    ui: &mut dyn CommandUi,
    existing_tools: Option<&[String]>,
) -> Option<Vec<String>> {
    let mut choices = vec![
        ChoiceItem::new(
            "Full Agentic",
            "Files, shell, web search, and MCP (serialized write lane)",
        ),
        ChoiceItem::new(
            "Read-Only + Web Search",
            "Parallel-safe analysis without file writes or shell",
        ),
    ];
    let has_custom = existing_tools.is_some_and(|t| {
        let ro = default_read_only_tools();
        !t.is_empty() && !t.iter().all(|x| ro.contains(x))
    });
    if has_custom {
        choices.push(ChoiceItem::new(
            "Keep Custom Tool Allowlist",
            "Preserve imported custom tool list",
        ));
    }
    match ui.prompt_choice(
        "Tool Permissions",
        "Choose tool access for this teammate:",
        &choices,
    ) {
        Ok(Some(0)) => None,
        Ok(Some(1)) => Some(default_read_only_tools()),
        Ok(Some(2)) if has_custom => existing_tools.map(|t| t.to_vec()),
        _ => existing_tools.map(|t| t.to_vec()),
    }
}

fn handle_import_subagent(session: &InteractiveSession, ui: &mut dyn CommandUi, store: &CoopStore) {
    let subagents = mint_core::subagents::list_subagents(Some(&session.current_dir));
    if subagents.is_empty() {
        ui.push_notice("No subagents found to import.");
        return;
    }
    let choices: Vec<ChoiceItem> = subagents
        .iter()
        .map(|s| {
            let desc = if s.description.is_empty() {
                s.source_path.clone()
            } else {
                s.description.clone()
            };
            ChoiceItem::new(s.name.clone(), desc)
        })
        .collect();
    let Ok(Some(idx)) = ui.prompt_choice(
        "Import Subagent into Co-op",
        "Pick an existing subagent from .agents/subagents/, mint-agents/, or builtins:",
        &choices,
    ) else {
        return;
    };
    let Some(picked) = subagents.get(idx) else {
        return;
    };
    match store.import_subagent(&picked.name, Some(&session.current_dir)) {
        Ok(agent) => ui.push_notice(format!(
            "Imported @{} ({} · {}) into Co-op roster.",
            agent.handle, agent.name, agent.role
        )),
        Err(err) => ui.push_notice(format!("Failed to import subagent: {err}")),
    }
}

fn open_agent_dm(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    agent_id: &str,
) {
    let ws = session.current_dir.to_string_lossy().to_string();
    match store.get_or_create_dm_room(agent_id, Some(&ws)) {
        Ok(dm) => enter_coop_room(session, ui, store, &dm),
        Err(err) => ui.push_notice(format!("Failed to open DM: {err}")),
    }
}

fn handle_toggle_room_mode(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    room: &CoopRoom,
) {
    let next_mode = match room.routing_mode {
        CoopRoutingMode::Lead => CoopRoutingMode::Broadcast,
        CoopRoutingMode::Broadcast => CoopRoutingMode::Lead,
    };
    let draft = CoopRoomDraft {
        id: Some(room.id.clone()),
        name: room.name.clone(),
        topic: Some(room.topic.clone()),
        workspace_path: room.workspace_path.clone(),
        routing_mode: Some(next_mode),
        lead_agent_id: room.lead_agent_id.clone(),
        member_agent_ids: room.member_agent_ids.clone(),
        folder_name: room.folder_name.clone(),
    };
    match store.save_room(&draft) {
        Ok(updated) => enter_coop_room(session, ui, store, &updated),
        Err(err) => ui.push_notice(format!("Failed to update room mode: {err}")),
    }
}

fn handle_create_room(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    agents: &[CoopAgent],
) {
    let Ok(Some(name)) = ui.prompt_text("New Co-op Channel", "Channel name (e.g. launch)", None)
    else {
        return;
    };
    let topic = ui
        .prompt_text("Channel Topic", "Short description (optional)", None)
        .ok()
        .flatten()
        .unwrap_or_default();
    let mode_idx = ui
        .prompt_choice(
            "Routing Mode",
            "How should agents coordinate in this channel?",
            &[
                ChoiceItem::new(
                    "Lead-led",
                    "Team Lead splits work and delegates in parallel",
                ),
                ChoiceItem::new("Broadcast", "Auto-pick relevant teammates per message"),
            ],
        )
        .ok()
        .flatten()
        .unwrap_or(0);
    let routing_mode = if mode_idx == 1 {
        CoopRoutingMode::Broadcast
    } else {
        CoopRoutingMode::Lead
    };
    let member_ids: Vec<String> = agents.iter().map(|a| a.id.clone()).collect();
    let draft = CoopRoomDraft {
        id: None,
        name,
        topic: Some(topic),
        workspace_path: Some(session.current_dir.to_string_lossy().to_string()),
        routing_mode: Some(routing_mode),
        lead_agent_id: member_ids.first().cloned(),
        member_agent_ids: member_ids,
        folder_name: None,
    };
    match store.save_room(&draft) {
        Ok(room) => enter_coop_room(session, ui, store, &room),
        Err(err) => ui.push_notice(format!("Failed to create room: {err}")),
    }
}

async fn handle_create_agent(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
) {
    let Some((provider, model)) =
        prompt_agent_provider_and_model(session, ui, "Select Model · New AI Teammate", None, None)
            .await
    else {
        return;
    };
    let effective_provider = provider
        .as_deref()
        .unwrap_or(session.config.ai_provider.as_str());
    let (default_name, default_handle, default_color) = provider_identity(effective_provider);
    let Ok(Some(name)) = ui.prompt_text(
        "New AI Teammate",
        "Agent name (defaults to Provider name)",
        Some(&default_name),
    ) else {
        return;
    };
    let handle = ui
        .prompt_text("Agent @handle", "Mention handle", Some(&default_handle))
        .ok()
        .flatten()
        .map(|s| s.trim().trim_start_matches('@').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or(default_handle);
    let role = ui
        .prompt_text(
            "Agent Role",
            "Role badge (e.g. Builder, Research)",
            Some("Specialist"),
        )
        .ok()
        .flatten()
        .unwrap_or_else(|| "Specialist".into());
    let tools = prompt_agent_tools(ui, None);
    let prompt = ui
        .prompt_text("System Prompt", "What does this agent specialize in?", None)
        .ok()
        .flatten()
        .unwrap_or_default();
    let draft = CoopAgentDraft {
        id: None,
        handle,
        name,
        role,
        color: Some(default_color.into()),
        avatar: Some(effective_provider.to_string()),
        provider,
        model,
        system_prompt: prompt,
        tools,
        source_subagent: None,
    };
    match store.save_agent(&draft) {
        Ok(agent) => {
            // If currently inside a team channel, include the new teammate immediately so the panel updates live.
            if let Some(active_id) = session.active_coop_room.clone()
                && let Ok(Some(active_room)) = store.get_room(&active_id)
                && active_room.kind == CoopRoomKind::Channel
                && !active_room
                    .member_agent_ids
                    .iter()
                    .any(|id| id == &agent.id)
            {
                let mut next_members = active_room.member_agent_ids.clone();
                next_members.push(agent.id.clone());
                let room_draft = CoopRoomDraft {
                    id: Some(active_room.id.clone()),
                    name: active_room.name.clone(),
                    topic: Some(active_room.topic.clone()),
                    workspace_path: active_room.workspace_path.clone(),
                    routing_mode: Some(active_room.routing_mode),
                    lead_agent_id: active_room.lead_agent_id.clone(),
                    member_agent_ids: next_members,
                    folder_name: active_room.folder_name.clone(),
                };
                if let Ok(updated_room) = store.save_room(&room_draft) {
                    enter_coop_room(session, ui, store, &updated_room);
                }
            }
            ui.push_notice(format!(
                "Created Co-op agent @{} ({} · {} · {}).",
                agent.handle,
                agent.name,
                agent.role,
                format_agent_model_summary(&session.config, &agent)
            ));
        }
        Err(err) => ui.push_notice(format!("Failed to create agent: {err}")),
    }
}

async fn handle_new_menu(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    agents: &[CoopAgent],
) {
    let Ok(Some(choice)) = ui.prompt_choice(
        "New in Co-op",
        "Create a team channel, add an AI teammate, or import a subagent:",
        &[
            ChoiceItem::new(
                "+ New AI Teammate",
                "Add an AI teammate with provider, model, and role",
            ),
            ChoiceItem::new("+ New Team Channel", "Create a multi-agent Co-op channel"),
            ChoiceItem::new(
                "Import Subagent (.md)",
                "Import an existing .agents/subagents/ or mint-agents/ profile",
            ),
        ],
    ) else {
        return;
    };
    match choice {
        0 => handle_create_agent(session, ui, store).await,
        1 => handle_create_room(session, ui, store, agents),
        2 => handle_import_subagent(session, ui, store),
        _ => {}
    }
}

async fn handle_change_agent_model(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    agent: &CoopAgent,
) {
    let Some((provider, model)) = prompt_agent_provider_and_model(
        session,
        ui,
        &format!("Select Model · @{}", agent.handle),
        agent.provider.as_deref(),
        agent.model.as_deref(),
    )
    .await
    else {
        return;
    };
    let prev_effective = agent
        .provider
        .as_deref()
        .unwrap_or(session.config.ai_provider.as_str());
    let next_effective = provider
        .as_deref()
        .unwrap_or(session.config.ai_provider.as_str());
    let provider_changed = !prev_effective.eq_ignore_ascii_case(next_effective);
    let (next_name, next_handle, next_color) = provider_identity(next_effective);
    let draft = CoopAgentDraft {
        id: Some(agent.id.clone()),
        handle: if provider_changed {
            next_handle
        } else {
            agent.handle.clone()
        },
        name: if provider_changed {
            next_name
        } else {
            agent.name.clone()
        },
        role: agent.role.clone(),
        color: Some(next_color.into()),
        avatar: Some(next_effective.to_string()),
        provider,
        model,
        system_prompt: agent.system_prompt.clone(),
        tools: agent.tools.clone(),
        source_subagent: agent.source_subagent.clone(),
    };
    match store.save_agent(&draft) {
        Ok(updated) => {
            if let Some(active_id) = session.active_coop_room.clone()
                && let Ok(Some(active_room)) = store.get_room(&active_id)
            {
                enter_coop_room(session, ui, store, &active_room);
            }
            ui.push_notice(format!(
                "Updated @{} ({}) → {}.",
                updated.handle,
                updated.name,
                format_agent_model_summary(&session.config, &updated)
            ));
        }
        Err(err) => ui.push_notice(format!("Failed to update agent model: {err}")),
    }
}

async fn handle_edit_agent(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    agent: &CoopAgent,
) {
    let Ok(Some(name)) = ui.prompt_text("Agent Name", "Display name", Some(&agent.name)) else {
        return;
    };
    let role = ui
        .prompt_text("Agent Role", "Role badge", Some(&agent.role))
        .ok()
        .flatten()
        .unwrap_or_else(|| agent.role.clone());
    let (provider, model) = prompt_agent_provider_and_model(
        session,
        ui,
        &format!("Select Model · @{}", agent.handle),
        agent.provider.as_deref(),
        agent.model.as_deref(),
    )
    .await
    .unwrap_or_else(|| (agent.provider.clone(), agent.model.clone()));
    let prev_effective = agent
        .provider
        .as_deref()
        .unwrap_or(session.config.ai_provider.as_str());
    let next_effective = provider
        .as_deref()
        .unwrap_or(session.config.ai_provider.as_str());
    let provider_changed = !prev_effective.eq_ignore_ascii_case(next_effective);
    let (_, next_handle, next_color) = provider_identity(next_effective);
    let tools = prompt_agent_tools(ui, agent.tools.as_deref());
    let prompt = ui
        .prompt_text(
            "System Prompt",
            "Persona & instructions",
            Some(&agent.system_prompt),
        )
        .ok()
        .flatten()
        .unwrap_or_else(|| agent.system_prompt.clone());

    let draft = CoopAgentDraft {
        id: Some(agent.id.clone()),
        handle: if provider_changed {
            next_handle
        } else {
            agent.handle.clone()
        },
        name,
        role,
        color: Some(next_color.into()),
        avatar: Some(next_effective.to_string()),
        provider,
        model,
        system_prompt: prompt,
        tools,
        source_subagent: agent.source_subagent.clone(),
    };
    match store.save_agent(&draft) {
        Ok(updated) => {
            if let Some(active_id) = session.active_coop_room.clone()
                && let Ok(Some(active_room)) = store.get_room(&active_id)
            {
                enter_coop_room(session, ui, store, &active_room);
            }
            ui.push_notice(format!(
                "Updated Co-op agent @{} ({} · {}).",
                updated.handle, updated.name, updated.role
            ));
        }
        Err(err) => ui.push_notice(format!("Failed to update agent: {err}")),
    }
}

fn handle_delete_agent(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    agent: &CoopAgent,
) {
    if ui
        .prompt_confirm(
            &format!("Delete agent {} (@{})?", agent.name, agent.handle),
            false,
        )
        .unwrap_or(false)
    {
        match store.delete_agent(&agent.id) {
            Ok(_) => {
                if let Some(active) = session.active_coop_room.clone() {
                    if let Ok(Some(active_room)) = store.get_room(&active) {
                        enter_coop_room(session, ui, store, &active_room);
                    } else {
                        leave_coop_mode(session, ui);
                    }
                }
                ui.push_notice(format!("Deleted Co-op agent @{}.", agent.handle));
            }
            Err(err) => ui.push_notice(format!("Failed to delete agent: {err}")),
        }
    }
}

async fn handle_agent_action_menu(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    agent: &CoopAgent,
) {
    enum AgentMenuAction {
        DirectMessage,
        ChangeModel,
        EditAgent,
        RemoveFromRoom(CoopRoom),
        DeleteAgent,
    }

    let mut choices = vec![
        ChoiceItem::new(
            format!("Direct Message @{}", agent.handle),
            "Open a 1-on-1 Co-op DM with this teammate",
        ),
        ChoiceItem::new("Change Model", "Switch provider & model for this agent"),
        ChoiceItem::new(
            "Edit Agent",
            "Update name, role, provider/model, tools, and prompt",
        ),
    ];
    let mut actions = vec![
        AgentMenuAction::DirectMessage,
        AgentMenuAction::ChangeModel,
        AgentMenuAction::EditAgent,
    ];

    if let Some(active_id) = session.active_coop_room.as_deref()
        && let Ok(Some(active_room)) = store.get_room(active_id)
        && active_room.kind == CoopRoomKind::Channel
        && active_room
            .member_agent_ids
            .iter()
            .any(|id| id == &agent.id)
        && active_room.member_agent_ids.len() > 1
    {
        choices.push(ChoiceItem::new(
            format!("Remove from #{}", active_room.name),
            "Remove this teammate from the current channel without deleting them",
        ));
        actions.push(AgentMenuAction::RemoveFromRoom(active_room));
    }

    choices.push(ChoiceItem::new(
        "Delete Agent",
        "Remove this agent from Co-op and all rooms",
    ));
    actions.push(AgentMenuAction::DeleteAgent);

    let Ok(Some(idx)) = ui.prompt_choice(
        &format!("{} (@{})", agent.name, agent.handle),
        &format!(
            "Current model: {}",
            format_agent_model_summary(&session.config, agent)
        ),
        &choices,
    ) else {
        return;
    };

    match actions.into_iter().nth(idx) {
        Some(AgentMenuAction::DirectMessage) => open_agent_dm(session, ui, store, &agent.id),
        Some(AgentMenuAction::ChangeModel) => {
            handle_change_agent_model(session, ui, store, agent).await;
        }
        Some(AgentMenuAction::EditAgent) => {
            handle_edit_agent(session, ui, store, agent).await;
        }
        Some(AgentMenuAction::RemoveFromRoom(room)) => {
            let next_members: Vec<String> = room
                .member_agent_ids
                .iter()
                .filter(|id| *id != &agent.id)
                .cloned()
                .collect();
            let next_lead = room
                .lead_agent_id
                .clone()
                .filter(|id| next_members.contains(id))
                .or_else(|| next_members.first().cloned());
            let draft = CoopRoomDraft {
                id: Some(room.id.clone()),
                name: room.name.clone(),
                topic: Some(room.topic.clone()),
                workspace_path: room.workspace_path.clone(),
                routing_mode: Some(room.routing_mode),
                lead_agent_id: next_lead,
                member_agent_ids: next_members,
                folder_name: room.folder_name.clone(),
            };
            match store.save_room(&draft) {
                Ok(updated) => {
                    enter_coop_room(session, ui, store, &updated);
                    ui.push_notice(format!("Removed @{} from #{}.", agent.handle, updated.name));
                }
                Err(err) => ui.push_notice(format!("Failed to remove agent from channel: {err}")),
            }
        }
        Some(AgentMenuAction::DeleteAgent) => handle_delete_agent(session, ui, store, agent),
        None => {}
    }
}

async fn handle_manage_agents(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    agents: &[CoopAgent],
) {
    if agents.is_empty() {
        ui.push_notice("No Co-op agents exist yet.");
        return;
    }
    let choices: Vec<ChoiceItem> = agents
        .iter()
        .map(|a| {
            ChoiceItem::new(
                format!("@{} · {}", a.handle, a.name),
                format!(
                    "{} · {}",
                    a.role,
                    format_agent_model_summary(&session.config, a)
                ),
            )
        })
        .collect();
    let Ok(Some(idx)) = ui.prompt_choice(
        "Manage Agents",
        "Select an agent to edit or delete:",
        &choices,
    ) else {
        return;
    };
    let Some(agent) = agents.get(idx) else {
        return;
    };
    handle_agent_action_menu(session, ui, store, agent).await;
}

fn handle_manage_rooms(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    rooms: &[CoopRoom],
    agents: &[CoopAgent],
) {
    let channels: Vec<&CoopRoom> = rooms
        .iter()
        .filter(|r| r.kind == CoopRoomKind::Channel)
        .collect();
    if channels.is_empty() {
        ui.push_notice("No Co-op channels exist yet.");
        return;
    }
    let choices: Vec<ChoiceItem> = channels
        .iter()
        .map(|r| {
            ChoiceItem::new(
                format!("#{}", r.name),
                format!("{} · {}", r.routing_mode.as_str(), r.topic),
            )
        })
        .collect();
    let Ok(Some(idx)) = ui.prompt_choice(
        "Manage Channels",
        "Select a channel to edit or delete:",
        &choices,
    ) else {
        return;
    };
    let Some(room) = channels.get(idx).copied() else {
        return;
    };
    let Ok(Some(action_idx)) = ui.prompt_choice(
        &format!("Manage #{}", room.name),
        "Choose an action:",
        &[
            ChoiceItem::new("Manage Members", "Add or remove teammates in this channel"),
            ChoiceItem::new("Edit Channel", "Update name, topic, and routing mode"),
            ChoiceItem::new(
                "Delete Channel",
                "Remove this channel and its message history",
            ),
        ],
    ) else {
        return;
    };

    if action_idx == 0 {
        if agents.is_empty() {
            ui.push_notice("No Co-op agents exist yet.");
            return;
        }
        let member_choices: Vec<ChoiceItem> = agents
            .iter()
            .map(|a| {
                let in_room = room.member_agent_ids.iter().any(|id| id == &a.id);
                let mark = if in_room { "[✓ Member]" } else { "[  Add  ]" };
                ChoiceItem::new(
                    format!("{mark} @{} · {}", a.handle, a.name),
                    format!(
                        "{} · {}",
                        a.role,
                        format_agent_model_summary(&session.config, a)
                    ),
                )
            })
            .collect();
        let Ok(Some(agent_idx)) = ui.prompt_choice(
            &format!("Channel #{} Members", room.name),
            "Select an agent to toggle membership in this channel:",
            &member_choices,
        ) else {
            return;
        };
        let Some(picked_agent) = agents.get(agent_idx) else {
            return;
        };
        let mut next_members = room.member_agent_ids.clone();
        if let Some(pos) = next_members.iter().position(|id| id == &picked_agent.id) {
            if next_members.len() <= 1 {
                ui.push_notice("A channel must keep at least 1 member.");
                return;
            }
            next_members.remove(pos);
        } else {
            next_members.push(picked_agent.id.clone());
        }
        let next_lead = room
            .lead_agent_id
            .clone()
            .filter(|id| next_members.contains(id))
            .or_else(|| next_members.first().cloned());
        let draft = CoopRoomDraft {
            id: Some(room.id.clone()),
            name: room.name.clone(),
            topic: Some(room.topic.clone()),
            workspace_path: room.workspace_path.clone(),
            routing_mode: Some(room.routing_mode),
            lead_agent_id: next_lead,
            member_agent_ids: next_members,
            folder_name: room.folder_name.clone(),
        };
        match store.save_room(&draft) {
            Ok(updated) => {
                if session.active_coop_room.as_deref() == Some(updated.id.as_str()) {
                    enter_coop_room(session, ui, store, &updated);
                } else {
                    ui.push_notice(format!(
                        "Updated #{} members ({} agents).",
                        updated.name,
                        updated.member_agent_ids.len()
                    ));
                }
            }
            Err(err) => ui.push_notice(format!("Failed to update channel members: {err}")),
        }
        return;
    }

    if action_idx == 2 {
        if ui
            .prompt_confirm(&format!("Delete channel #{}?", room.name), false)
            .unwrap_or(false)
        {
            match store.delete_room(&room.id) {
                Ok(_) => {
                    ui.push_notice(format!("Deleted Co-op channel #{}.", room.name));
                    if session.active_coop_room.as_deref() == Some(room.id.as_str()) {
                        leave_coop_mode(session, ui);
                    }
                }
                Err(err) => ui.push_notice(format!("Failed to delete channel: {err}")),
            }
        }
        return;
    }

    let Ok(Some(name)) = ui.prompt_text("Channel Name", "Channel name", Some(&room.name)) else {
        return;
    };
    let topic = ui
        .prompt_text("Channel Topic", "Short description", Some(&room.topic))
        .ok()
        .flatten()
        .unwrap_or_else(|| room.topic.clone());
    let mode_idx = ui
        .prompt_choice(
            "Routing Mode",
            "How should agents coordinate in this channel?",
            &[
                ChoiceItem::new(
                    "Lead-led",
                    "Team Lead splits work and delegates in parallel",
                ),
                ChoiceItem::new("Broadcast", "Auto-pick relevant teammates per message"),
            ],
        )
        .ok()
        .flatten()
        .unwrap_or(if room.routing_mode == CoopRoutingMode::Broadcast {
            1
        } else {
            0
        });
    let routing_mode = if mode_idx == 1 {
        CoopRoutingMode::Broadcast
    } else {
        CoopRoutingMode::Lead
    };

    let draft = CoopRoomDraft {
        id: Some(room.id.clone()),
        name,
        topic: Some(topic),
        workspace_path: room.workspace_path.clone(),
        routing_mode: Some(routing_mode),
        lead_agent_id: room.lead_agent_id.clone(),
        member_agent_ids: room.member_agent_ids.clone(),
        folder_name: room.folder_name.clone(),
    };
    match store.save_room(&draft) {
        Ok(updated) => {
            if session.active_coop_room.as_deref() == Some(updated.id.as_str()) {
                enter_coop_room(session, ui, store, &updated);
            } else {
                ui.push_notice(format!("Updated Co-op channel #{}.", updated.name));
            }
        }
        Err(err) => ui.push_notice(format!("Failed to update channel: {err}")),
    }
}

pub(super) async fn handle_coop_command(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    rest: &str,
) -> SlashResult {
    let trimmed = rest.trim();

    if trimmed.eq_ignore_ascii_case("leave") || trimmed.eq_ignore_ascii_case("exit") {
        leave_coop_mode(session, ui);
        return SlashResult::Handled;
    }

    let store = match CoopStore::open_default() {
        Ok(s) => s,
        Err(err) => {
            ui.push_notice(format!("Failed to open Co-op store: {err}"));
            return SlashResult::Handled;
        }
    };

    let agents = store.list_agents().unwrap_or_default();
    let rooms = store.list_rooms().unwrap_or_default();

    // Direct subcommands triggered by mouse clicks or typed shortcuts
    if !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("switch")
        && !trimmed.eq_ignore_ascii_case("menu")
    {
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let sub = parts.next().unwrap_or("").trim();
        let arg = parts.next().unwrap_or("").trim();

        if sub.eq_ignore_ascii_case("sessions") || sub.eq_ignore_ascii_case("session") {
            if let Some(active_id) = session.active_coop_room.as_deref()
                && let Some(active_room) = rooms.iter().find(|r| r.id == active_id)
            {
                handle_manage_sessions(session, ui, &store, active_room);
            } else {
                ui.push_notice("Enter a Co-op room or DM first to switch or manage sessions.");
            }
            return SlashResult::Handled;
        }

        if sub.eq_ignore_ascii_case("new-session") || sub.eq_ignore_ascii_case("fresh") {
            if let Some(active_id) = session.active_coop_room.as_deref()
                && let Some(active_room) = rooms.iter().find(|r| r.id == active_id)
            {
                let title = if arg.is_empty() { None } else { Some(arg) };
                handle_create_session(session, ui, &store, active_room, title);
            } else {
                ui.push_notice("Enter a Co-op room or DM first to start a new session.");
            }
            return SlashResult::Handled;
        }

        if sub.eq_ignore_ascii_case("mode") && arg.is_empty() {
            if let Some(active_id) = session.active_coop_room.as_deref()
                && let Some(active_room) = rooms
                    .iter()
                    .find(|r| r.id == active_id && r.kind == CoopRoomKind::Channel)
            {
                handle_toggle_room_mode(session, ui, &store, active_room);
            } else {
                ui.push_notice(
                    "Enter a Co-op team channel first to toggle Lead-led / Broadcast mode.",
                );
            }
            return SlashResult::Handled;
        }

        if sub.eq_ignore_ascii_case("new") && arg.is_empty() {
            handle_new_menu(session, ui, &store, &agents).await;
            return SlashResult::Handled;
        }

        if sub.eq_ignore_ascii_case("model") {
            let query = arg.trim_start_matches('@').to_ascii_lowercase();
            if query.is_empty() {
                handle_manage_agents(session, ui, &store, &agents).await;
            } else if let Some(agent) = agents.iter().find(|a| {
                a.handle.eq_ignore_ascii_case(&query) || a.name.eq_ignore_ascii_case(&query)
            }) {
                handle_change_agent_model(session, ui, &store, agent).await;
            } else {
                ui.push_notice(format!("No Co-op teammate matched '{arg}'."));
            }
            return SlashResult::Handled;
        }

        if sub.eq_ignore_ascii_case("agent") {
            let query = arg.trim_start_matches('@').to_ascii_lowercase();
            if query.is_empty() {
                handle_manage_agents(session, ui, &store, &agents).await;
            } else if let Some(agent) = agents.iter().find(|a| {
                a.handle.eq_ignore_ascii_case(&query) || a.name.eq_ignore_ascii_case(&query)
            }) {
                handle_agent_action_menu(session, ui, &store, agent).await;
            } else {
                ui.push_notice(format!("No Co-op teammate matched '{arg}'."));
            }
            return SlashResult::Handled;
        }

        let query = trimmed.trim_start_matches(['#', '@']).to_ascii_lowercase();
        if let Some(room) = rooms
            .iter()
            .find(|r| r.kind == CoopRoomKind::Channel && r.name.eq_ignore_ascii_case(&query))
        {
            enter_coop_room(session, ui, &store, room);
            return SlashResult::Handled;
        }
        if let Some(agent) = agents
            .iter()
            .find(|a| a.handle.eq_ignore_ascii_case(&query) || a.name.eq_ignore_ascii_case(&query))
        {
            open_agent_dm(session, ui, &store, &agent.id);
            return SlashResult::Handled;
        }
        ui.push_notice(format!(
            "No Co-op room or agent matched '{trimmed}'. Run `/co-op` to browse or create one."
        ));
        return SlashResult::Handled;
    }

    // Build interactive picker options
    enum PickAction {
        EnterRoom(CoopRoom),
        OpenDm(String),
        ManageSessions(CoopRoom),
        NewSession(CoopRoom),
        ToggleMode(CoopRoom),
        CreateRoom,
        CreateAgent,
        ImportSubagent,
        ManageAgents,
        ManageRooms,
        Leave,
    }

    let mut choices: Vec<ChoiceItem> = Vec::new();
    let mut actions: Vec<PickAction> = Vec::new();

    for room in rooms.iter().filter(|r| r.kind == CoopRoomKind::Channel) {
        let active_tag = if session.active_coop_room.as_deref() == Some(room.id.as_str()) {
            " (active)"
        } else {
            ""
        };
        choices.push(ChoiceItem::new(
            format!("#{}{active_tag}", room.name),
            format!(
                "{} · {} agents · {}",
                room.routing_mode.as_str(),
                room.member_agent_ids.len(),
                room.topic
            ),
        ));
        actions.push(PickAction::EnterRoom(room.clone()));
    }

    for agent in &agents {
        choices.push(ChoiceItem::new(
            format!("@{} · {} [DM]", agent.handle, agent.name),
            format!(
                "{} · {}",
                agent.role,
                format_agent_model_summary(&session.config, agent)
            ),
        ));
        actions.push(PickAction::OpenDm(agent.id.clone()));
    }

    if let Some(active_id) = session.active_coop_room.as_deref()
        && let Some(active_room) = rooms.iter().find(|r| r.id == active_id)
    {
        let room_label = if active_room.kind == CoopRoomKind::Dm {
            format!("DM {}", active_room.name)
        } else {
            format!("#{}", active_room.name)
        };
        choices.push(ChoiceItem::new(
            format!("Sessions in {room_label} (Switch / Manage)"),
            "Resume a previous session, rename, delete, or start a fresh context",
        ));
        actions.push(PickAction::ManageSessions(active_room.clone()));

        choices.push(ChoiceItem::new(
            format!("+ New Session in {room_label}"),
            "Start a clean session in this room without prior context",
        ));
        actions.push(PickAction::NewSession(active_room.clone()));

        if active_room.kind == CoopRoomKind::Channel {
            let next_mode = match active_room.routing_mode {
                CoopRoutingMode::Lead => "Broadcast",
                CoopRoutingMode::Broadcast => "Lead",
            };
            choices.push(ChoiceItem::new(
                format!("Switch #{} mode → {next_mode}", active_room.name),
                "Toggle between Lead-led delegation and Broadcast auto-routing",
            ));
            actions.push(PickAction::ToggleMode(active_room.clone()));
        }
    }

    choices.push(ChoiceItem::new(
        "+ New Team Channel",
        "Create a multi-agent Co-op channel",
    ));
    actions.push(PickAction::CreateRoom);

    choices.push(ChoiceItem::new(
        "+ New AI Teammate",
        "Create a custom agent with provider, model, permissions, and system prompt",
    ));
    actions.push(PickAction::CreateAgent);

    choices.push(ChoiceItem::new(
        "Import Subagent (.md)",
        "Import an existing .agents/subagents/ or mint-agents/ profile into Co-op",
    ));
    actions.push(PickAction::ImportSubagent);

    choices.push(ChoiceItem::new(
        "Manage Agents (Edit / Delete)",
        "Configure provider, model, tools, or delete a teammate",
    ));
    actions.push(PickAction::ManageAgents);

    choices.push(ChoiceItem::new(
        "Manage Channels (Edit / Delete)",
        "Edit channel topic/mode or delete a team channel",
    ));
    actions.push(PickAction::ManageRooms);

    if session.active_coop_room.is_some() {
        choices.push(ChoiceItem::new(
            "Leave Co-op mode",
            "Return to standard single-agent Mint Chat",
        ));
        actions.push(PickAction::Leave);
    }

    let picked = match ui.prompt_choice(
        "Co-op Multi-Agent Workspace",
        "Pick a channel, open a 1-on-1 agent DM, or manage rooms & teammates:",
        &choices,
    ) {
        Ok(Some(idx)) => idx,
        _ => return SlashResult::Handled,
    };

    match actions.into_iter().nth(picked) {
        Some(PickAction::EnterRoom(room)) => enter_coop_room(session, ui, &store, &room),
        Some(PickAction::OpenDm(agent_id)) => open_agent_dm(session, ui, &store, &agent_id),
        Some(PickAction::ManageSessions(room)) => {
            handle_manage_sessions(session, ui, &store, &room);
        }
        Some(PickAction::NewSession(room)) => {
            handle_create_session(session, ui, &store, &room, None);
        }
        Some(PickAction::ToggleMode(room)) => handle_toggle_room_mode(session, ui, &store, &room),
        Some(PickAction::CreateRoom) => handle_create_room(session, ui, &store, &agents),
        Some(PickAction::CreateAgent) => handle_create_agent(session, ui, &store).await,
        Some(PickAction::ImportSubagent) => handle_import_subagent(session, ui, &store),
        Some(PickAction::ManageAgents) => handle_manage_agents(session, ui, &store, &agents).await,
        Some(PickAction::ManageRooms) => handle_manage_rooms(session, ui, &store, &rooms, &agents),
        Some(PickAction::Leave) => leave_coop_mode(session, ui),
        None => {}
    }

    SlashResult::Handled
}
