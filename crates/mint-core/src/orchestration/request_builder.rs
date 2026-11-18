use super::*;

pub async fn resolve_github_links(message: &str, config: &MintConfig) -> String {
    // Check if a GitHub MCP server is configured in Settings
    let github_mcp_configured = crate::mcp::configured_mcp_servers(config)
        .ok()
        .map(|servers| servers.contains_key("github"))
        .unwrap_or(false);

    if github_mcp_configured {
        // If GitHub MCP is active, we let it handle the repo via tool calls
        // to avoid duplicate/redundant context.
        return message.to_string();
    }

    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r"https?://(?:www\.)?github\.com/([a-zA-Z0-9\-_.]+)/([a-zA-Z0-9\-_.]+)")
            .unwrap()
    });

    let mut resolved_msg = message.to_string();
    let mut resolved_repos = std::collections::HashSet::new();

    for caps in re.captures_iter(message) {
        if let (Some(owner_match), Some(repo_match)) = (caps.get(1), caps.get(2)) {
            let owner = owner_match.as_str();
            let mut repo = repo_match.as_str().to_string();
            if repo.ends_with(".git") {
                repo = repo[..repo.len() - 4].to_string();
            }
            let repo_clean: String = repo
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
                .collect();

            let repo_key = format!("{owner}/{repo_clean}");
            if resolved_repos.insert(repo_key.clone())
                && let Ok(summary) =
                    crate::code_tools::fetch_github_repo_summary(owner, &repo_clean).await
            {
                resolved_msg.push_str(&format!(
                        "\n\n--- Auto-Resolved GitHub Metadata for {} ---\n{}\n--------------------------------------------",
                        repo_key, summary
                    ));
            }
        }
    }
    resolved_msg
}


pub(crate) fn truncate_for_context(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut truncated: String = text.chars().take(max_chars).collect();
    truncated.push_str("... [truncated]");
    truncated
}

/// Deduplicates building user content blocks across plain chat enrichment and agent turn initialization.
pub(crate) fn build_user_content_blocks(
    text: String,
    image_data: Option<&str>,
    audio_data: Option<&str>,
    video_data: Option<&str>,
) -> Vec<ContentBlock> {
    let mut content = vec![ContentBlock::Text { text }];
    if let Some(image_data) = image_data {
        for img in image_data.split_whitespace() {
            content.push(ContentBlock::Image {
                data_uri: img.to_owned(),
            });
        }
    }
    if let Some(audio_data) = audio_data {
        for aud in audio_data.split_whitespace() {
            content.push(ContentBlock::Audio {
                data_uri: aud.to_owned(),
            });
        }
    }
    if let Some(video_data) = video_data {
        for vid in video_data.split_whitespace() {
            content.push(ContentBlock::Video {
                data_uri: vid.to_owned(),
            });
        }
    }
    content
}

pub(super) fn construct_dynamic_memory_context(
    config: &MintConfig,
    memory: &MemoryStore,
    chat_id: &str,
    root: Option<&Path>,
    query: &str,
    include_recent_transcript: bool,
) -> String {
    let mut context = String::new();
    let workspace_str = root.map(|p| p.to_string_lossy().into_owned());
    append_memory_context(
        &mut context,
        memory,
        chat_id,
        workspace_str.as_deref(),
        Some(query),
        config.semantic_fact_recall,
        include_recent_transcript,
    );
    if config.memory_recall
        && let Some(recall) = render_recalled_messages(memory, chat_id, query)
    {
        context = format!("{}\n\n{}", context.trim(), recall)
            .trim()
            .to_owned();
    }
    context.trim().to_owned()
}

pub(super) fn construct_system_prompt(
    config: &MintConfig,
    memory: &MemoryStore,
    chat_id: &str,
    root: &Path,
    resolved_task: &str,
    plan_mode: bool,
    system_prompt_native: bool,
    user_name: Option<&str>,
    pinned_mcp_server: Option<&str>,
) -> String {
    let mut system_prompt = build_system_prompt(
        config,
        plan_mode,
        system_prompt_native,
        user_name,
        pinned_mcp_server,
    );
    // Keep native system prompts static across turns so KV/prompt caches stay valid;
    // dynamic query-dependent memory is attached to the current turn's user message.
    if !system_prompt_native {
        let dynamic = construct_dynamic_memory_context(
            config,
            memory,
            chat_id,
            Some(root),
            resolved_task,
            true,
        );
        if !dynamic.is_empty() {
            system_prompt = format!("{}\n\n{}", system_prompt.trim(), dynamic);
        }
    }
    system_prompt
}

pub(super) fn enrich_request(
    config: &MintConfig,
    memory: &MemoryStore,
    request: &ChatRequest,
) -> Result<ChatRequest, MemoryError> {
    let mut enriched = request.clone();

    // If structured messages were not explicitly provided, build conversation history messages
    // so multi-turn context is preserved natively in plain chat mode across all native providers.
    let is_native = config.tool_calling_mode() == ToolCallingMode::Native;
    if is_native && enriched.messages.is_none() {
        let history = build_conversation_history_messages(
            memory,
            &request_chat_id(request),
            CONTEXT_LIMIT,
            MAX_CONTEXT_MESSAGE_CHARS,
        );
        if !history.is_empty() {
            let mut messages = history;
            let content = build_user_content_blocks(
                request.message.clone(),
                request.image_data_uri.as_deref(),
                request.audio_data_uri.as_deref(),
                request.video_data_uri.as_deref(),
            );
            messages.push(ChatMessage {
                role: ChatRole::User,
                content,
            });
            enriched.messages = Some(messages);
        }
    }

    let dynamic = construct_dynamic_memory_context(
        config,
        memory,
        &request_chat_id(request),
        request.workspace_path.as_deref().map(Path::new),
        &request.message,
        enriched.messages.is_none(),
    );
    if !dynamic.is_empty() {
        if let Some(ref mut messages) = enriched.messages
            && let Some(last) = messages.last_mut()
            && last.role == ChatRole::User
        {
            if let Some(ContentBlock::Text { text }) = last.content.first_mut() {
                *text = format!("{dynamic}\n\n{text}");
            } else {
                last.content.insert(0, ContentBlock::Text { text: dynamic });
            }
        } else {
            enriched.system_instruction =
                format!("{}\n\n{}", enriched.system_instruction.trim(), dynamic)
                    .trim()
                    .to_owned();
        }
    }

    // Inject active AI model/provider context to system instructions
    let active_model_info = format!(
        "\n\n[Active Environment Context]\n\
         You are running on: {}\n\
         Using AI Model: {}\n",
        config.ai_provider,
        config.active_model()
    );
    enriched.system_instruction.push_str(&active_model_info);

    Ok(enriched)
}

pub(super) fn request_chat_id(request: &ChatRequest) -> String {
    let raw = request
        .chat_id
        .as_deref()
        .map(str::trim)
        .filter(|chat_id| !chat_id.is_empty())
        .unwrap_or(DEFAULT_CONVERSATION_ID);
    crate::agent::memory::scoped_chat_id(raw, request.workspace_path.as_deref())
}

use crate::prompts::agent::build_system_prompt;


pub(super) fn resolve_agent_config(
    config: &MintConfig,
    agent_id: Option<&str>,
    trajectory: &[String],
) -> (MintConfig, String, Option<String>, Option<String>) {
    if !config.enable_agent_collaboration {
        return (config.clone(), "".to_string(), None, None);
    }

    let enabled_agents: Vec<&crate::config::AgentConfig> =
        config.agents.iter().filter(|a| a.enabled).collect();
    if enabled_agents.is_empty() {
        return (config.clone(), "".to_string(), None, None);
    }

    let active_agent = if let Some(id) = agent_id {
        enabled_agents.iter().find(|a| a.id == id).copied()
    } else {
        // Multi-Agent Pipeline Collaboration (Planner -> Coder -> Reviewer)
        let plan_created = trajectory
            .iter()
            .any(|step| step.contains("- Action: create_plan"));
        if !plan_created {
            if let Some(planner) = enabled_agents.iter().find(|a| a.id == "planner") {
                Some(*planner)
            } else {
                enabled_agents.iter().find(|a| a.id == "coder").copied()
            }
        } else {
            // Check if edits have been made to verify
            let edits_made = trajectory.iter().any(|step| {
                step.contains("- Action: write_file") || step.contains("- Action: apply_patch")
            });
            if edits_made {
                if let Some(last_step) = trajectory.last() {
                    if last_step.contains("- Action: write_file")
                        || last_step.contains("- Action: apply_patch")
                    {
                        if let Some(reviewer) = enabled_agents.iter().find(|a| a.id == "reviewer") {
                            Some(*reviewer)
                        } else {
                            enabled_agents.iter().find(|a| a.id == "coder").copied()
                        }
                    } else {
                        enabled_agents.iter().find(|a| a.id == "coder").copied()
                    }
                } else {
                    enabled_agents.iter().find(|a| a.id == "coder").copied()
                }
            } else {
                enabled_agents.iter().find(|a| a.id == "coder").copied()
            }
        }
    };

    let Some(agent) = active_agent else {
        return (config.clone(), "".to_string(), None, None);
    };

    let mut cfg_clone = config.clone();
    cfg_clone.ai_provider = agent.provider.clone();
    cfg_clone.gemini_model = agent.model.clone();
    cfg_clone.openai_model = agent.model.clone();
    cfg_clone.anthropic_model = agent.model.clone();
    cfg_clone.openrouter_model = agent.model.clone();
    cfg_clone.deepseek_model = agent.model.clone();
    cfg_clone.hf_model = agent.model.clone();
    cfg_clone.local_model_name = agent.model.clone();
    cfg_clone.ollama_model = agent.model.clone();

    if let Some(key) = &agent.api_key
        && !key.trim().is_empty()
    {
        match agent.provider.as_str() {
            "gemini" => cfg_clone.api_key = key.clone(),
            "openai" => cfg_clone.openai_api_key = key.clone(),
            "anthropic" => cfg_clone.anthropic_api_key = key.clone(),
            "openrouter" => cfg_clone.openrouter_api_key = key.clone(),
            "deepseek" => cfg_clone.deepseek_api_key = key.clone(),
            "huggingface" => cfg_clone.hf_api_key = key.clone(),
            _ => {}
        }
    }

    (
        cfg_clone,
        agent.system_instruction.clone(),
        Some(agent.name.clone()),
        Some(agent.model.clone()),
    )
}

