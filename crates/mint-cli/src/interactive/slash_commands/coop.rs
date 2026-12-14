//! Interactive `/co-op` slash command workflow for Full-Screen TUI and Classic CLI.

use mint_core::coop::{
    CoopAgent, CoopAgentDraft, CoopRoom, CoopRoomDraft, CoopRoomKind, CoopRoutingMode,
    CoopSenderKind, CoopStore, default_read_only_tools,
};

use super::*;
use crate::interactive::chat_tui::format_coop_speaker_header;

pub(super) fn format_coop_banner(room: &CoopRoom, member_count: usize) -> String {
    if room.kind == CoopRoomKind::Dm {
        format!(
            "DM {} ({}) · /co-op switch · /co-op leave",
            room.name, room.topic
        )
    } else {
        let mode = match room.routing_mode {
            CoopRoutingMode::Lead => "Lead",
            CoopRoutingMode::Broadcast => "Broadcast",
        };
        format!(
            "#{} · {} · {} agents · @handle or @all · /co-op switch · /co-op leave",
            room.name, mode, member_count
        )
    }
}

fn enter_coop_room(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    room: &CoopRoom,
) {
    session.active_coop_room = Some(room.id.clone());
    let banner = format_coop_banner(room, room.member_agent_ids.len());
    ui.set_coop_banner(Some(banner));
    ui.clear_transcript();

    let agents = store.list_agents().unwrap_or_default();
    let room_members: Vec<&CoopAgent> = room
        .member_agent_ids
        .iter()
        .filter_map(|id| agents.iter().find(|a| &a.id == id))
        .collect();

    if room.kind == CoopRoomKind::Channel {
        let mut mentions = vec![(
            "@all".to_string(),
            format!("Ask all {} teammates in #{}", room_members.len(), room.name),
        )];
        for a in &room_members {
            mentions.push((
                format!("@{}", a.handle),
                format!("{} · {}", a.name, a.role),
            ));
        }
        ui.set_coop_mentions(mentions);

        let roster: Vec<String> = room_members
            .iter()
            .map(|a| format!("@{} ({})", a.handle, a.role))
            .collect();
        ui.push_notice(format!(
            "Entered Co-op #{} ({:?} mode) — Teammates: {}\nType a message to work together, @handle to target an agent, or /co-op leave to return to Chat.",
            room.name,
            room.routing_mode,
            roster.join(", ")
        ));
    } else {
        ui.set_coop_mentions(Vec::new());
        ui.push_notice(format!(
            "Opened Co-op DM with {} ({}). Type /co-op leave to return to Chat.",
            room.name, room.topic
        ));
    }

    if let Ok(messages) = store.list_messages(&room.id, 16) {
        for msg in messages {
            match msg.sender_kind {
                CoopSenderKind::User => {
                    ui.push_command_output(format!("You › {}", msg.content));
                }
                CoopSenderKind::Agent => {
                    let name = msg.agent_name.as_deref().unwrap_or("Agent");
                    let role = msg.agent_role.as_deref().unwrap_or("Agent");
                    let header = format_coop_speaker_header(
                        name,
                        role,
                        msg.model.as_deref().unwrap_or(""),
                    );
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
    ui.set_coop_banner(None);
    ui.set_coop_mentions(Vec::new());
    ui.reload_transcript(&session.chat_id, &session.current_dir);
    ui.push_notice("Left Co-op mode — back to standard Mint Chat.");
}

fn prompt_agent_provider_and_model(
    ui: &mut dyn CommandUi,
    initial_provider: Option<&str>,
    initial_model: Option<&str>,
) -> (Option<String>, Option<String>) {
    let provider_options = [
        ("", "Use Mint Default Provider"),
        ("gemini", "Google Gemini"),
        ("anthropic", "Anthropic Claude"),
        ("openai", "OpenAI"),
        ("opencode", "OpenCode"),
        ("openrouter", "OpenRouter"),
        ("deepseek", "DeepSeek"),
        ("huggingface", "HuggingFace"),
        ("ollama", "Ollama"),
        ("local_openai", "LM Studio / Local"),
    ];
    let choices: Vec<ChoiceItem> = provider_options
        .iter()
        .map(|(id, label)| {
            let marker = if initial_provider.unwrap_or("") == *id {
                " (current)"
            } else {
                ""
            };
            ChoiceItem::new(format!("{label}{marker}"), if id.is_empty() { "Inherits active Mint provider/model" } else { *id })
        })
        .collect();
    let provider = match ui.prompt_choice(
        "Agent Provider",
        "Choose provider override for this teammate (Esc keeps current):",
        &choices,
    ) {
        Ok(Some(idx)) => {
            let id = provider_options[idx].0;
            if id.is_empty() {
                None
            } else {
                Some(id.to_string())
            }
        }
        _ => initial_provider.map(ToString::to_string),
    };

    let model = if provider.is_some() {
        ui.prompt_text(
            "Agent Model Override",
            "Model ID (leave blank for provider default)",
            initial_model,
        )
        .ok()
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    } else {
        None
    };

    (provider, model)
}

fn prompt_agent_tools(
    ui: &mut dyn CommandUi,
    existing_tools: Option<&[String]>,
) -> Option<Vec<String>> {
    let mut choices = vec![
        ChoiceItem::new("Full Agentic", "Files, shell, web search, and MCP (serialized write lane)"),
        ChoiceItem::new("Read-Only + Web Search", "Parallel-safe analysis without file writes or shell"),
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
    match ui.prompt_choice("Tool Permissions", "Choose tool access for this teammate:", &choices) {
        Ok(Some(0)) => None,
        Ok(Some(1)) => Some(default_read_only_tools()),
        Ok(Some(2)) if has_custom => existing_tools.map(|t| t.to_vec()),
        _ => existing_tools.map(|t| t.to_vec()),
    }
}

fn handle_import_subagent(
    session: &InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
) {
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

fn handle_manage_agents(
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
                    a.model
                        .as_deref()
                        .or(a.provider.as_deref())
                        .unwrap_or("Default model")
                ),
            )
        })
        .collect();
    let Ok(Some(idx)) = ui.prompt_choice("Manage Agents", "Select an agent to edit or delete:", &choices) else {
        return;
    };
    let Some(agent) = agents.get(idx) else {
        return;
    };
    let Ok(Some(action_idx)) = ui.prompt_choice(
        &format!("Manage {} (@{})", agent.name, agent.handle),
        "Choose an action:",
        &[
            ChoiceItem::new("Edit Agent", "Update name, role, provider/model, tools, and prompt"),
            ChoiceItem::new("Delete Agent", "Remove this agent from Co-op and all rooms"),
        ],
    ) else {
        return;
    };

    if action_idx == 1 {
        if ui
            .prompt_confirm(&format!("Delete agent {} (@{})?", agent.name, agent.handle), false)
            .unwrap_or(false)
        {
            match store.delete_agent(&agent.id) {
                Ok(_) => {
                    ui.push_notice(format!("Deleted Co-op agent @{}.", agent.handle));
                    if let Some(active) = session.active_coop_room.clone()
                        && store.get_room(&active).ok().flatten().is_none()
                    {
                        leave_coop_mode(session, ui);
                    }
                }
                Err(err) => ui.push_notice(format!("Failed to delete agent: {err}")),
            }
        }
        return;
    }

    let Ok(Some(name)) = ui.prompt_text("Agent Name", "Display name", Some(&agent.name)) else {
        return;
    };
    let role = ui
        .prompt_text("Agent Role", "Role badge", Some(&agent.role))
        .ok()
        .flatten()
        .unwrap_or_else(|| agent.role.clone());
    let (provider, model) = prompt_agent_provider_and_model(
        ui,
        agent.provider.as_deref(),
        agent.model.as_deref(),
    );
    let tools = prompt_agent_tools(ui, agent.tools.as_deref());
    let prompt = ui
        .prompt_text("System Prompt", "Persona & instructions", Some(&agent.system_prompt))
        .ok()
        .flatten()
        .unwrap_or_else(|| agent.system_prompt.clone());

    let draft = CoopAgentDraft {
        id: Some(agent.id.clone()),
        handle: agent.handle.clone(),
        name,
        role,
        color: Some(agent.color.clone()),
        avatar: Some(agent.avatar.clone()),
        provider,
        model,
        system_prompt: prompt,
        tools,
        source_subagent: agent.source_subagent.clone(),
    };
    match store.save_agent(&draft) {
        Ok(updated) => ui.push_notice(format!(
            "Updated Co-op agent @{} ({} · {}).",
            updated.handle, updated.name, updated.role
        )),
        Err(err) => ui.push_notice(format!("Failed to update agent: {err}")),
    }
}

fn handle_manage_rooms(
    session: &mut InteractiveSession,
    ui: &mut dyn CommandUi,
    store: &CoopStore,
    rooms: &[CoopRoom],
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
    let Ok(Some(idx)) = ui.prompt_choice("Manage Channels", "Select a channel to edit or delete:", &choices) else {
        return;
    };
    let Some(room) = channels.get(idx).copied() else {
        return;
    };
    let Ok(Some(action_idx)) = ui.prompt_choice(
        &format!("Manage #{}", room.name),
        "Choose an action:",
        &[
            ChoiceItem::new("Edit Channel", "Update name, topic, and routing mode"),
            ChoiceItem::new("Delete Channel", "Remove this channel and its message history"),
        ],
    ) else {
        return;
    };

    if action_idx == 1 {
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
                ChoiceItem::new("Lead-led", "Team Lead splits work and delegates in parallel"),
                ChoiceItem::new("Broadcast", "Auto-pick relevant teammates per message"),
            ],
        )
        .ok()
        .flatten()
        .unwrap_or(if room.routing_mode == CoopRoutingMode::Broadcast { 1 } else { 0 });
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

pub(super) fn handle_coop_command(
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

    // Direct jump by room name or @agent handle (`switch` / `menu` opens the interactive picker)
    if !trimmed.is_empty()
        && !trimmed.eq_ignore_ascii_case("switch")
        && !trimmed.eq_ignore_ascii_case("menu")
    {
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
            let ws = session.current_dir.to_string_lossy().to_string();
            match store.get_or_create_dm_room(&agent.id, Some(&ws)) {
                Ok(dm) => enter_coop_room(session, ui, &store, &dm),
                Err(err) => ui.push_notice(format!("Failed to open DM: {err}")),
            }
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
                agent.model.as_deref().unwrap_or("Default model")
            ),
        ));
        actions.push(PickAction::OpenDm(agent.id.clone()));
    }

    if let Some(active_id) = session.active_coop_room.as_deref()
        && let Some(active_room) = rooms
            .iter()
            .find(|r| r.id == active_id && r.kind == CoopRoomKind::Channel)
    {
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
        Some(PickAction::OpenDm(agent_id)) => {
            let ws = session.current_dir.to_string_lossy().to_string();
            match store.get_or_create_dm_room(&agent_id, Some(&ws)) {
                Ok(dm) => enter_coop_room(session, ui, &store, &dm),
                Err(err) => ui.push_notice(format!("Failed to open DM: {err}")),
            }
        }
        Some(PickAction::ToggleMode(room)) => {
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
                Ok(updated) => enter_coop_room(session, ui, &store, &updated),
                Err(err) => ui.push_notice(format!("Failed to update room mode: {err}")),
            }
        }
        Some(PickAction::CreateRoom) => {
            let Ok(Some(name)) = ui.prompt_text("New Co-op Channel", "Channel name (e.g. launch)", None) else {
                return SlashResult::Handled;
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
                        ChoiceItem::new("Lead-led", "Team Lead splits work and delegates in parallel"),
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
                Ok(room) => enter_coop_room(session, ui, &store, &room),
                Err(err) => ui.push_notice(format!("Failed to create room: {err}")),
            }
        }
        Some(PickAction::CreateAgent) => {
            let Ok(Some(name)) = ui.prompt_text("New AI Teammate", "Agent name (e.g. Nova)", None) else {
                return SlashResult::Handled;
            };
            let role = ui
                .prompt_text("Agent Role", "Role badge (e.g. Designer, Security)", Some("Specialist"))
                .ok()
                .flatten()
                .unwrap_or_else(|| "Specialist".into());
            let (provider, model) = prompt_agent_provider_and_model(ui, None, None);
            let tools = prompt_agent_tools(ui, None);
            let prompt = ui
                .prompt_text("System Prompt", "What does this agent specialize in?", None)
                .ok()
                .flatten()
                .unwrap_or_default();
            let draft = CoopAgentDraft {
                id: None,
                handle: name.clone(),
                name,
                role,
                color: Some("#14b8a6".into()),
                avatar: Some("✦".into()),
                provider,
                model,
                system_prompt: prompt,
                tools,
                source_subagent: None,
            };
            match store.save_agent(&draft) {
                Ok(agent) => {
                    ui.push_notice(format!(
                        "Created Co-op agent @{} ({} · {}). Run `/co-op` to chat or add to a room.",
                        agent.handle, agent.name, agent.role
                    ));
                }
                Err(err) => ui.push_notice(format!("Failed to create agent: {err}")),
            }
        }
        Some(PickAction::ImportSubagent) => handle_import_subagent(session, ui, &store),
        Some(PickAction::ManageAgents) => handle_manage_agents(session, ui, &store, &agents),
        Some(PickAction::ManageRooms) => handle_manage_rooms(session, ui, &store, &rooms),
        Some(PickAction::Leave) => leave_coop_mode(session, ui),
        None => {}
    }

    SlashResult::Handled
}
