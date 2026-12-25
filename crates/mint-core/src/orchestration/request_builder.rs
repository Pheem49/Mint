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

const CLI_FALLBACK_CONTEXT_LIMIT: usize = 6;
const CLI_FALLBACK_MAX_MESSAGE_CHARS: usize = 1500;

/// Returns `(turn_limit, max_chars_per_message)` for flat transcript fallback.
/// CLI adapters (`agy`, `claude`, `codex`, `opencode`) normally preserve full
/// context via `--resume` / `--session`; when a cold fallback is needed, keep
/// the injected transcript compact so it does not spike input tokens.
fn transcript_budget_for_config(config: &MintConfig) -> (usize, usize) {
    if crate::provider_auth::auth_method_for_provider(config, &config.ai_provider)
        == crate::provider_auth::ProviderAuthMethod::Cli
    {
        (CLI_FALLBACK_CONTEXT_LIMIT, CLI_FALLBACK_MAX_MESSAGE_CHARS)
    } else {
        (CONTEXT_LIMIT, MAX_CONTEXT_MESSAGE_CHARS)
    }
}

pub(super) fn construct_system_prompt(
    config: &MintConfig,
    memory: &MemoryStore,
    chat_id: &str,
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
    // Keep system prompts static across turns so KV/prompt caches stay 100% valid.
    // Only the static user profile is attached here; cross-session facts and past
    // conversations are retrieved on-demand via the `memory_recall` tool.
    if !config.active_ollama_has_custom_system() && !config.is_small_local_model() {
        if let Some(profile) = render_static_profile_context(memory) {
            system_prompt = format!("{}\n\n{}", system_prompt.trim(), profile);
        }
        if let Some(wiki_index) = render_wiki_index_context(None) {
            system_prompt = format!("{}\n\n{}", system_prompt.trim(), wiki_index);
        }
    }
    let (transcript_limit, transcript_max_chars) = transcript_budget_for_config(config);
    if !system_prompt_native
        && let Some(transcript) =
            render_conversation_transcript(memory, chat_id, transcript_limit, transcript_max_chars)
    {
        system_prompt = format!(
            "{}\n\nRecent conversation context:\n{}",
            system_prompt.trim(),
            transcript
        );
    }
    system_prompt
}

pub(super) fn enrich_request(
    config: &MintConfig,
    memory: &MemoryStore,
    request: &ChatRequest,
) -> Result<ChatRequest, MemoryError> {
    enrich_request_with_custom_persona(
        config,
        memory,
        request,
        config.active_ollama_has_custom_system(),
        config.is_small_local_model(),
    )
}

pub(super) fn enrich_request_with_custom_persona(
    config: &MintConfig,
    memory: &MemoryStore,
    request: &ChatRequest,
    has_custom_modelfile_system: bool,
    is_small_local_model: bool,
) -> Result<ChatRequest, MemoryError> {
    let mut enriched = request.clone();
    let chat_id = request_chat_id(request);

    // If structured messages were not explicitly provided, build conversation history messages
    // so multi-turn context is preserved natively in plain chat mode across all chat providers
    // (including Ollama models like `luna:270m` or `gemma3` that aren't on the agent tool-calling allowlist).
    let supports_structured_messages =
        config.ai_provider == "ollama" || config.tool_calling_mode() == ToolCallingMode::Native;
    if supports_structured_messages && enriched.messages.is_none() {
        let history = build_conversation_history_messages(
            memory,
            &chat_id,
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

    // Modern Harness Session Isolation:
    // - Never mutate the user's message (`messages.last_mut()`) with cross-session facts or profile dumps.
    // - For standard models (excluding custom-persona Modelfiles and <1.5B small models), place only
    //   the compact, static `User Profile Information` in `system_instruction` (preserving 100% KV cache).
    // - For legacy non-native providers where `enriched.messages` is None, also append the current
    //   session's conversation transcript to `system_instruction`.
    let skip_profile_injection = has_custom_modelfile_system || is_small_local_model;
    if !skip_profile_injection {
        if let Some(profile) = render_static_profile_context(memory) {
            enriched.system_instruction =
                format!("{}\n\n{}", enriched.system_instruction.trim(), profile)
                    .trim()
                    .to_owned();
        }
        if let Some(wiki_index) = render_wiki_index_context(request.workspace_path.as_deref()) {
            enriched.system_instruction =
                format!("{}\n\n{}", enriched.system_instruction.trim(), wiki_index)
                    .trim()
                    .to_owned();
        }
    }
    let (transcript_limit, transcript_max_chars) = transcript_budget_for_config(config);
    if !supports_structured_messages
        && enriched.messages.is_none()
        && let Some(transcript) =
            render_conversation_transcript(memory, &chat_id, transcript_limit, transcript_max_chars)
    {
        enriched.system_instruction = format!(
            "{}\n\nRecent conversation context:\n{}",
            enriched.system_instruction.trim(),
            transcript
        )
        .trim()
        .to_owned();
    }

    // `agy` keeps one conversation per chat in Chat mode too, so a follow-up
    // sends only the new message; repeating the prompt and history piles them up.
    if config.ai_provider == "gemini"
        && !supports_structured_messages
        && enriched.messages.is_none()
        && enriched.cli_resume_prompt.is_none()
        && !request.message.trim().is_empty()
    {
        enriched.cli_resume_prompt = Some(format!(
            "New user message in this conversation:\n{}\n\nReply directly in plain Markdown.",
            request.message.trim()
        ));
    }

    // Do not inject `[Active Environment Context]` when `system_instruction` is intentionally
    // empty for an Ollama model with a custom Modelfile SYSTEM layer, because any non-empty
    // system message sent to Ollama's `/api/chat` overwrites the Modelfile's SYSTEM block.
    let preserve_empty_modelfile_system =
        has_custom_modelfile_system && enriched.system_instruction.trim().is_empty();
    if !preserve_empty_modelfile_system {
        let active_model_info = format!(
            "\n\n[Active Environment Context]\n\
             You are running on: {}\n\
             Using AI Model: {}\n",
            config.ai_provider,
            config.active_model()
        );
        enriched.system_instruction.push_str(&active_model_info);
    }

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
    cfg_clone.opencode_model = agent.model.clone();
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
            "opencode" => cfg_clone.opencode_api_key = key.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_memory_store(name: &str) -> MemoryStore {
        let path = std::env::temp_dir().join(format!(
            "mint-req-builder-{name}-{}-{}.sqlite",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let _ = std::fs::remove_file(&path);
        MemoryStore::open(path)
    }

    #[test]
    fn enrich_request_preserves_custom_ollama_modelfile_system_and_skips_cross_session_pollution() {
        let memory = temp_memory_store("luna-custom");
        memory.set_profile("name", "Pheem").unwrap();
        memory
            .set_profile(
                "preferences",
                "Default language is Thai. Prefers TypeScript.",
            )
            .unwrap();
        memory
            .add_fact(
                "user",
                None,
                "The user's creator handle on weaodot.xyz is irisuare.",
                Some("old-chat"),
                None,
            )
            .unwrap();

        // Simulate custom Ollama Modelfile directory for `custom-luna:270m`
        let dir = std::env::temp_dir().join(format!(
            "mint-ollama-enrich-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let manifest_dir = dir.join("manifests/registry.ollama.ai/library/custom-luna");
        let blobs_dir = dir.join("blobs");
        std::fs::create_dir_all(&manifest_dir).unwrap();
        std::fs::create_dir_all(&blobs_dir).unwrap();
        let sys_digest = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        std::fs::write(
            blobs_dir.join(sys_digest.replace(':', "-")),
            "You are Luna, a friendly female conversational companion.",
        )
        .unwrap();
        std::fs::write(
            manifest_dir.join("270m"),
            serde_json::to_string(&serde_json::json!({
                "schemaVersion": 2,
                "layers": [
                    { "mediaType": "application/vnd.ollama.image.system", "digest": sys_digest }
                ]
            }))
            .unwrap(),
        )
        .unwrap();

        // Record one completed turn in the CURRENT chat to verify in-chat history still works
        memory
            .add_interaction_for_chat(
                "chat-luna",
                "hi",
                "สวัสดีค่ะ ฉันชื่อลูน่า",
                "ollama",
                "custom-luna:270m",
            )
            .unwrap();

        let mut cfg = MintConfig::default();
        cfg.ai_provider = "ollama".into();
        cfg.ollama_model = "custom-luna:270m".into();

        let req = ChatRequest {
            message: "what you name".into(),
            system_instruction: String::new(),
            chat_id: Some("chat-luna".into()),
            ..Default::default()
        };

        let enriched = enrich_request_with_custom_persona(&cfg, &memory, &req, true, true).unwrap();

        // 1. System instruction must stay completely empty so Ollama's Modelfile SYSTEM is not overwritten
        assert_eq!(
            enriched.system_instruction, "",
            "system_instruction must stay empty for custom Modelfile SYSTEM, got: {:?}",
            enriched.system_instruction
        );

        // 2. Current-conversation multi-turn history must be preserved, but cross-session profile/facts
        // must NOT be dumped into the user message
        let msgs = enriched
            .messages
            .expect("should build current chat history messages");
        assert_eq!(msgs.len(), 3);
        let last_user_text = match &msgs[2].content[0] {
            ContentBlock::Text { text } => text.as_str(),
            other => panic!("expected text content block, got: {other:?}"),
        };
        assert_eq!(
            last_user_text, "what you name",
            "user turn must not be polluted with cross-session facts: {last_user_text:?}"
        );
        assert!(!last_user_text.contains("weaodot.xyz"));
        assert!(!last_user_text.contains("irisuare"));
        assert!(!last_user_text.contains("User Profile Information"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enrich_request_isolates_user_message_from_cross_session_facts_across_all_providers() {
        let memory = temp_memory_store("all-providers-isolation");
        memory.set_profile("name", "Pheem").unwrap();
        memory
            .set_profile(
                "preferences",
                "Default language is Thai. Prefers TypeScript.",
            )
            .unwrap();
        memory
            .add_fact(
                "user",
                None,
                "The user's creator handle on weaodot.xyz is irisuare.",
                Some("old-chat"),
                None,
            )
            .unwrap();
        memory
            .add_interaction_for_chat(
                "chat-current",
                "สวัสดี",
                "สวัสดีค่ะพี่ภีม!",
                "gemini",
                "gemini-2.5-flash",
            )
            .unwrap();

        let mut cfg = MintConfig::default();
        cfg.ai_provider = "gemini".into();
        cfg.gemini_model = "gemini-2.5-flash".into();

        let req = ChatRequest {
            message: "วันนี้ทำอะไรดี".into(),
            system_instruction: "You are Mint.".into(),
            chat_id: Some("chat-current".into()),
            ..Default::default()
        };

        let enriched = enrich_request(&cfg, &memory, &req).unwrap();

        // 1. User message must be 100% clean (no Remembered facts or User Profile prepended)
        let msgs = enriched
            .messages
            .expect("should build current chat history");
        assert_eq!(msgs.len(), 3);
        let last_user_text = match &msgs[2].content[0] {
            ContentBlock::Text { text } => text.as_str(),
            other => panic!("expected text content block, got: {other:?}"),
        };
        assert_eq!(
            last_user_text, "วันนี้ทำอะไรดี",
            "user message must be strictly isolated from cross-chat facts: {last_user_text:?}"
        );

        // 2. Static User Profile lives in system_instruction (for 100% prompt cache stability),
        // while cross-chat Remembered facts are NOT auto-injected into system_instruction
        assert!(enriched.system_instruction.contains("User Name: Pheem"));
        assert!(
            !enriched.system_instruction.contains("weaodot.xyz"),
            "cross-chat facts must only be retrieved on-demand via memory_recall: {:?}",
            enriched.system_instruction
        );
    }

    #[test]
    fn memory_recall_searches_facts_and_cross_session_history_in_thai_and_english() {
        let memory = temp_memory_store("memory-recall-deep");
        memory
            .add_fact(
                "user",
                None,
                "The user's website is https://weaodot.xyz and creator handle is irisuare.",
                Some("chat-old-1"),
                None,
            )
            .unwrap();
        memory
            .add_interaction_for_chat(
                "chat-old-2",
                "ช่วยตั้งค่าเซิร์ฟเวอร์สำหรับโปรเจกต์คอสเพลย์หน่อย",
                "ตั้งค่า Cloudflare R2 สำหรับโปรเจกต์คอสเพลย์เรียบร้อยแล้วค่ะ",
                "gemini",
                "gemini-2.5-flash",
            )
            .unwrap();

        // Query 1: English query matching a remembered fact from a brand-new chat
        let fact_res = crate::orchestration::tools::misc::execute_memory_recall_with_store(
            &memory,
            "chat-brand-new",
            None,
            "weaodot",
        )
        .unwrap();
        assert!(
            fact_res.contains("https://weaodot.xyz"),
            "memory_recall must surface matching facts from the facts table: {fact_res}"
        );

        // Query 2: Thai query matching a past conversation from a different chat session
        let thai_res = crate::orchestration::tools::misc::execute_memory_recall_with_store(
            &memory,
            "chat-brand-new",
            None,
            "คอสเพลย์",
        )
        .unwrap();
        assert!(
            thai_res.contains("Cloudflare R2"),
            "memory_recall must search across past chat sessions with full Unicode/Thai support: {thai_res}"
        );

        // Query 3: User profile query returns user_profile (name & preferences)
        memory.set_profile("name", "Pheem").unwrap();
        memory
            .set_profile(
                "preferences",
                "Always explain code step-by-step. Prefers TypeScript.",
            )
            .unwrap();
        let profile_res = crate::orchestration::tools::misc::execute_memory_recall_with_store(
            &memory,
            "chat-brand-new",
            None,
            "user profile",
        )
        .unwrap();
        assert!(
            profile_res.contains("User Name: Pheem") && profile_res.contains("Prefers TypeScript"),
            "memory_recall must return User Profile on profile query: {profile_res}"
        );

        // Query 4: Completely unrelated query must return 'No memory found' instead of unrelated recent facts
        let miss_res = crate::orchestration::tools::misc::execute_memory_recall_with_store(
            &memory,
            "chat-brand-new",
            None,
            "quantum_chromodynamics_xyz987",
        )
        .unwrap();
        assert!(
            miss_res.starts_with("No memory found matching:"),
            "unrelated query must not leak unrelated facts: {miss_res}"
        );
    }

    #[test]
    fn cli_auth_caps_fallback_transcript_budget_while_non_cli_keeps_full_budget() {
        let memory = temp_memory_store("cli-fallback-transcript-cap");
        let chat_id = "chat-cli-fallback";
        let long_body = "x".repeat(3000);
        for idx in 1..=10 {
            memory
                .add_interaction_for_chat(
                    chat_id,
                    &format!("turn-{idx}-user {long_body}"),
                    &format!("turn-{idx}-assistant"),
                    "gemini",
                    "gemini-helium",
                )
                .unwrap();
        }

        let mut cli_cfg = MintConfig::default();
        cli_cfg.ai_provider = "gemini".into();
        cli_cfg.gemini_auth_method = "cli".into();

        let cli_prompt =
            construct_system_prompt(&cli_cfg, &memory, chat_id, false, false, None, None);
        // Only the last 6 turns (turns 5..=10) should be included for CLI fallback.
        assert!(!cli_prompt.contains("turn-1-user"));
        assert!(!cli_prompt.contains("turn-4-user"));
        assert!(cli_prompt.contains("turn-5-user"));
        assert!(cli_prompt.contains("turn-10-user"));
        // Long message must be truncated near CLI_FALLBACK_MAX_MESSAGE_CHARS (1500), not 3000.
        assert!(!cli_prompt.contains(&"x".repeat(2000)));

        // Non-CLI legacy JsonPrompt provider keeps the full 15-turn / 4000-char budget.
        let mut legacy_cfg = MintConfig::default();
        legacy_cfg.ai_provider = "huggingface".into();
        let legacy_prompt =
            construct_system_prompt(&legacy_cfg, &memory, chat_id, false, false, None, None);
        assert!(legacy_prompt.contains("turn-1-user"));
        assert!(legacy_prompt.contains("turn-10-user"));
        assert!(legacy_prompt.contains(&"x".repeat(2500)));
    }
}
