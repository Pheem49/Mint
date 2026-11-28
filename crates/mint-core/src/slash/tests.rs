#[cfg(test)]
mod tests {
    use super::super::*;

    // These tests only ever pass a fresh `MintConfig::default()` into `execute`
    // and assert on the returned `SlashResponse` / the in-memory mutation. No
    // command in the engine persists to disk: `cmd_models` sets fields directly
    // (never `MintConfig::set_active_model`, which self-`save_config`s), and the
    // one chat-history write (`provider_change`) is `cfg!(test)`-guarded. So
    // there is deliberately no config-path fixture here to get wrong — an
    // earlier attempt at one (`XDG_CONFIG_HOME` override + a sentinel-file test)
    // had an ordering bug that overwrote the developer's real config twice.

    fn req(input: &str) -> SlashRequest {
        SlashRequest {
            input: input.to_string(),
            cwd: None,
            surface: None,
            chat_id: None,
        }
    }

    fn req_surface(input: &str, surface: &str) -> SlashRequest {
        SlashRequest {
            input: input.to_string(),
            cwd: None,
            surface: Some(surface.to_string()),
            chat_id: None,
        }
    }

    #[test]
    fn mint_web_command_is_registered_and_validates_usage_on_all_surfaces() {
        for surface in ["cli", "desktop", "web"] {
            assert!(catalog::SLASH_COMMANDS.iter().any(
                |spec| spec.token == "/mint-web" && spec.surfaces.iter().any(|s| s == surface)
            ));
            match execute(
                &req_surface("/mint-web unexpected", surface),
                &mut MintConfig::default(),
            ) {
                SlashResponse::Message { markdown } => {
                    assert!(markdown.contains("Usage: /mint-web"))
                }
                _ => panic!("Mint Web command was not routed on {surface}"),
            }
        }
    }

    #[test]
    fn release_notes_are_available_on_every_surface() {
        for surface in ["cli", "desktop", "web"] {
            for cmd in [
                "/release-notes",
                "/release_notes",
                "/release-note",
                "/release_note",
            ] {
                match execute(&req_surface(cmd, surface), &mut MintConfig::default()) {
                    SlashResponse::Message { markdown } => {
                        assert!(
                            markdown.starts_with("# Release Notes - Mint Agent"),
                            "failed for command {cmd} on {surface}"
                        );
                    }
                    other => panic!(
                        "expected release notes for {cmd} on {surface}, got {}",
                        serde_json::to_value(other).unwrap()
                    ),
                }
            }
        }
    }

    #[test]
    fn remember_without_text_shows_usage() {
        // The no-arg path returns before opening the memory store, so this
        // stays in line with the "no slash test persists to disk" rule above.
        let mut cfg = MintConfig::default();
        match execute(&req("/remember"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Usage: /remember"));
            }
            other => panic!(
                "expected usage message, got {:?}",
                serde_json::to_value(other)
            ),
        }
    }

    #[test]
    fn unknown_and_cli_only_are_not_handled() {
        let mut cfg = MintConfig::default();
        assert!(matches!(
            execute(&req("/nonsense"), &mut cfg),
            SlashResponse::NotHandled
        ));
        assert!(matches!(
            execute(&req("/bg do a thing"), &mut cfg),
            SlashResponse::NotHandled
        ));
        assert!(matches!(
            execute(&req("hello not a slash"), &mut cfg),
            SlashResponse::NotHandled
        ));
    }

    #[test]
    fn autoskill_on_flips_config() {
        let mut cfg = MintConfig::default();
        cfg.auto_skill_writing = false;
        match execute(&req("/autoskill on"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(cfg.auto_skill_writing);
                assert!(effects.contains(&SlashEffect::ConfigChanged));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
    }

    #[test]
    fn autofacts_off_flips_config() {
        let mut cfg = MintConfig::default();
        assert!(cfg.auto_fact_extraction);
        match execute(&req("/autofacts off"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(!cfg.auto_fact_extraction);
                assert!(effects.contains(&SlashEffect::ConfigChanged));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
    }

    #[test]
    fn factrecall_off_flips_config() {
        let mut cfg = MintConfig::default();
        assert!(cfg.semantic_fact_recall);
        match execute(&req("/factrecall off"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(!cfg.semantic_fact_recall);
                assert!(effects.contains(&SlashEffect::ConfigChanged));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
    }

    #[test]
    fn autoskill_no_arg_needs_choice() {
        let mut cfg = MintConfig::default();
        assert!(matches!(
            execute(&req("/autoskill"), &mut cfg),
            SlashResponse::NeedsChoice { .. }
        ));
    }

    #[test]
    fn fast_toggle_writes_extra() {
        let mut cfg = MintConfig::default();
        match execute(&req("/fast on"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert_eq!(
                    cfg.extra.get("fastMode"),
                    Some(&serde_json::Value::Bool(true))
                );
                assert!(effects.contains(&SlashEffect::FastModeChanged { enabled: true }));
            }
            _ => panic!("expected Applied"),
        }
    }

    #[test]
    fn clear_reports_history_cleared() {
        let mut cfg = MintConfig::default();
        match execute(&req("/clear"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(effects.contains(&SlashEffect::HistoryCleared));
            }
            _ => panic!("expected Applied"),
        }
    }

    #[test]
    fn models_provider_then_model_two_step() {
        let mut cfg = MintConfig::default();
        // provider given, no model -> model picker (gemini has static presets)
        match execute(&req("/models gemini"), &mut cfg) {
            SlashResponse::NeedsChoice {
                command, options, ..
            } => {
                assert_eq!(command, "/models gemini");
                assert!(!options.is_empty());
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }
        // provider + model -> applied
        match execute(&req("/models gemini gemini-2.5-flash"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert_eq!(cfg.ai_provider, "gemini");
                assert_eq!(cfg.gemini_model, "gemini-2.5-flash");
                assert!(
                    effects
                        .iter()
                        .any(|e| matches!(e, SlashEffect::ProviderChanged { .. }))
                );
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
    }

    #[test]
    fn cd_reports_workspace_changed() {
        let mut cfg = MintConfig::default();
        let tmp = std::env::temp_dir();
        match execute(&req(&format!("/cd {}", tmp.display())), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(
                    effects
                        .iter()
                        .any(|e| matches!(e, SlashEffect::WorkspaceChanged { .. }))
                );
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
        assert!(matches!(
            execute(&req("/cd /no/such/dir/xyz"), &mut cfg),
            SlashResponse::Message { .. }
        ));
    }

    #[test]
    fn mcp_allow_mutates_config() {
        let mut cfg = MintConfig::default();
        match execute(&req("/mcp allow srv toolA"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(effects.contains(&SlashEffect::ConfigChanged));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
        let allowed = &cfg.extra["allowedMcpTools"]["srv"];
        assert_eq!(allowed[0], "toolA");
    }

    #[test]
    fn mcp_add_disable_edit_remove_round_trip() {
        let mut cfg = MintConfig::default();

        assert!(matches!(
            execute(&req("/mcp add demo sh -c cat"), &mut cfg),
            SlashResponse::Applied { .. }
        ));
        assert_eq!(cfg.extra["mcpServers"]["demo"]["command"], "sh");
        assert_eq!(cfg.extra["mcpServers"]["demo"]["args"][1], "cat");

        execute(&req("/mcp disable demo"), &mut cfg);
        assert_eq!(cfg.extra["mcpServers"]["demo"]["disabled"], true);
        execute(&req("/mcp enable demo"), &mut cfg);
        assert!(cfg.extra["mcpServers"]["demo"].get("disabled").is_none());

        execute(&req("/mcp edit demo icon 🧪"), &mut cfg);
        assert_eq!(cfg.extra["mcpServers"]["demo"]["icon"], "🧪");

        // `--allow-all` on add opts every tool in; plain add does not.
        execute(&req("/mcp add wide sh -c cat --allow-all"), &mut cfg);
        assert_eq!(cfg.extra["allowedMcpTools"]["wide"][0], "*");
        assert_eq!(cfg.extra["mcpServers"]["wide"]["args"][1], "cat");
        assert!(
            cfg.extra
                .get("allowedMcpTools")
                .and_then(|m| m.get("demo"))
                .is_none()
        );

        execute(&req("/mcp remove demo"), &mut cfg);
        assert!(
            cfg.extra["mcpServers"]
                .as_object()
                .unwrap()
                .get("demo")
                .is_none()
        );

        // Unknown server → not persisted, friendly message.
        assert!(matches!(
            execute(&req("/mcp disable ghost"), &mut cfg),
            SlashResponse::Message { .. }
        ));
    }

    #[test]
    fn review_timeout_slash_validates_without_corrupting_config_on_every_surface() {
        for surface in ["cli", "desktop", "web"] {
            let mut cfg = MintConfig::default();
            execute(&req_surface("/mcp add timer sh -c cat", surface), &mut cfg);
            for (field, value) in [("timeout", 1), ("timeoutSecs", 300), ("timeout-secs", 3600)] {
                let response = execute(
                    &req_surface(&format!("/mcp edit timer {field} {value}"), surface),
                    &mut cfg,
                );
                assert!(
                    matches!(response, SlashResponse::Applied { .. }),
                    "timeout edit was not applied on {surface}"
                );
                assert_eq!(cfg.extra["mcpServers"]["timer"]["timeoutSecs"], value);
            }
            let saved = cfg.extra.clone();
            for invalid in ["0", "3601", "1.5", "banana", ""] {
                assert!(matches!(
                    execute(
                        &req_surface(&format!("/mcp edit timer timeout {invalid}"), surface),
                        &mut cfg
                    ),
                    SlashResponse::Message { .. }
                ));
                assert_eq!(cfg.extra, saved, "invalid input modified config");
            }
            assert!(matches!(
                execute(
                    &req_surface("/mcp edit ghost timeout 600", surface),
                    &mut cfg
                ),
                SlashResponse::Message { .. }
            ));
            assert_eq!(cfg.extra, saved);
        }
    }

    #[test]
    fn mcp_registry_lists_the_catalog() {
        let mut cfg = MintConfig::default();
        match execute(&req("/mcp registry"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("catalog"));
                assert!(markdown.contains("filesystem"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }
    }

    #[test]
    fn plugin_enable_disable_flips_native_gate() {
        let mut cfg = MintConfig::default();

        match execute(&req("/plugin enable docker"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(effects.contains(&SlashEffect::ConfigChanged));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
        assert!(crate::native_plugin_enabled(&cfg, "docker"));
        execute(&req("/plugin disable docker"), &mut cfg);
        assert!(!crate::native_plugin_enabled(&cfg, "docker"));

        // `/plugins` with no args still opens the GUI view.
        assert!(matches!(
            execute(&req("/plugins"), &mut cfg),
            SlashResponse::Navigate { .. }
        ));
        // Unknown plugin name is rejected without touching config.
        assert!(matches!(
            execute(&req("/plugin enable nope"), &mut cfg),
            SlashResponse::Message { .. }
        ));
    }

    #[test]
    fn code_forwards_in_agent_mode() {
        let mut cfg = MintConfig::default();
        match execute(&req("/code fix the parser"), &mut cfg) {
            SlashResponse::ForwardToAgent {
                prompt, agent_mode, ..
            } => {
                assert_eq!(prompt, "fix the parser");
                assert!(agent_mode);
            }
            other => panic!(
                "expected ForwardToAgent, got {:?}",
                serde_json::to_value(other)
            ),
        }
    }

    #[test]
    fn responses_serialize_to_tagged_json() {
        let mut cfg = MintConfig::default();
        // `/fast on` -> Applied with a (previously tuple) effect variant.
        let json = serde_json::to_value(execute(&req("/fast on"), &mut cfg)).unwrap();
        assert_eq!(json["kind"], "applied");
        assert_eq!(json["effects"][1]["kind"], "fast_mode_changed");
        assert_eq!(json["effects"][1]["enabled"], true);
        // `/models` (no arg) -> NeedsChoice.
        let json = serde_json::to_value(execute(&req("/models"), &mut cfg)).unwrap();
        assert!(json["kind"] == "needs_choice" || json["kind"] == "message");
    }

    #[test]
    fn help_is_surface_aware() {
        let mut cfg = MintConfig::default();
        match execute(&req_surface("/help", "web"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("/cron"));
                assert!(!markdown.contains("`/bg`")); // cli-only, excluded from the gui list
            }
            _ => panic!("expected Message"),
        }
        match execute(&req_surface("/help", "cli"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("`/bg`")); // cli-only, present in the cli list
            }
            _ => panic!("expected Message"),
        }
    }

    #[test]
    fn mods_are_discoverable_in_help_on_every_surface() {
        for surface in ["cli", "desktop", "web"] {
            match execute(&req_surface("/help", surface), &mut MintConfig::default()) {
                SlashResponse::Message { markdown } => assert!(markdown.contains("`/mods`")),
                _ => panic!("expected help Message"),
            }
        }
    }

    #[test]
    fn plan_toggles_and_forwards_task() {
        let mut cfg = MintConfig::default();
        match execute(&req("/plan on"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(effects.contains(&SlashEffect::PlanModeChanged { enabled: true }));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
        match execute(&req("/plan off"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(effects.contains(&SlashEffect::PlanModeChanged { enabled: false }));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
        match execute(&req("/plan refactor database"), &mut cfg) {
            SlashResponse::ForwardToAgent {
                prompt,
                agent_mode,
                plan_mode,
            } => {
                assert_eq!(prompt, "refactor database");
                assert!(agent_mode);
                assert!(plan_mode);
            }
            other => panic!(
                "expected ForwardToAgent, got {:?}",
                serde_json::to_value(other)
            ),
        }

        let temp = std::env::temp_dir().join(format!("mint-core-plan-test-{}", std::process::id()));
        let plans_dir = temp.join(".agents").join("plans");
        std::fs::create_dir_all(&plans_dir).unwrap();
        std::fs::write(
            plans_dir.join("20261102-190000-arch.md"),
            "# Architecture Plan\n1. Module seam",
        )
        .unwrap();

        let req_ws = |input: &str| SlashRequest {
            input: input.to_string(),
            surface: Some("cli".to_string()),
            cwd: Some(temp.to_string_lossy().to_string()),
            chat_id: None,
        };

        match execute(&req_ws("/plan list"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Architecture Plan"));
                assert!(markdown.contains("20261102-190000-arch.md"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        match execute(&req_ws("/plan list 1"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("# Architecture Plan"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        match execute(&req_ws("/plan show 1"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("# Architecture Plan"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        let _ = std::fs::remove_dir_all(temp);
    }

    #[test]
    fn temperature_slash_command_inspection_override_and_reset() {
        let mut cfg = MintConfig {
            ai_provider: "deepseek".into(),
            deepseek_model: "deepseek-chat".into(),
            ..MintConfig::default()
        };

        // 1. Bare /temperature returns NeedsChoice with provider & active model options
        match execute(&req("/temperature"), &mut cfg) {
            SlashResponse::NeedsChoice {
                command, options, ..
            } => {
                assert_eq!(command, "/temperature");
                assert!(options.iter().any(|o| o.label.contains("deepseek-chat")));
                assert!(options.iter().any(|o| o.value == "deepseek"));
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }

        // 2. /temperature deepseek returns NeedsChoice for models
        match execute(&req("/temperature deepseek"), &mut cfg) {
            SlashResponse::NeedsChoice {
                command, options, ..
            } => {
                assert_eq!(command, "/temperature deepseek");
                assert!(options.iter().any(|o| o.value == "deepseek-chat"));
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }

        // 3. /temperature deepseek deepseek-chat returns NeedsChoice for presets
        match execute(&req("/temperature deepseek deepseek-chat"), &mut cfg) {
            SlashResponse::NeedsChoice {
                command, options, ..
            } => {
                assert_eq!(command, "/temperature deepseek deepseek-chat");
                assert!(options.iter().any(|o| o.value == "0.6"));
                assert!(options.iter().any(|o| o.value == "default"));
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }

        // 4. Set explicit temperature via full path /temperature <provider> <model> <temp>
        match execute(&req("/temperature deepseek deepseek-chat 0.65"), &mut cfg) {
            SlashResponse::Applied { effects, markdown } => {
                assert!(effects.contains(&SlashEffect::ConfigChanged));
                assert!(markdown.contains("0.65"));
                assert_eq!(cfg.model_temperatures.get("deepseek-chat"), Some(&0.65));
                assert_eq!(cfg.resolved_temperature(), 0.65);
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }

        // 5. Direct float shorthand sets on active model
        match execute(&req("/temperature 0.8"), &mut cfg) {
            SlashResponse::Applied { effects, markdown } => {
                assert!(effects.contains(&SlashEffect::ConfigChanged));
                assert!(markdown.contains("0.80"));
                assert_eq!(cfg.model_temperatures.get("deepseek-chat"), Some(&0.8));
                assert_eq!(cfg.resolved_temperature(), 0.8);
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }

        // 6. Reset to default
        match execute(&req("/temperature default"), &mut cfg) {
            SlashResponse::Applied { effects, markdown } => {
                assert!(effects.contains(&SlashEffect::ConfigChanged));
                assert!(markdown.contains("Auto"));
                assert_eq!(cfg.model_temperatures.get("deepseek-chat"), None);
                assert_eq!(cfg.resolved_temperature(), 0.6);
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }

        // 7. Status inspection shows smart default 0.60
        match execute(&req("/temperature status"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("0.60"));
                assert!(markdown.contains("DeepSeek"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        // 8. Validation bounds
        match execute(&req("/temperature 3.5"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("between 0.0 and 2.0"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        // 9. O1 model inspection shows Omitted in status
        cfg.ai_provider = "openai".into();
        cfg.openai_model = "o1-preview".into();
        match execute(&req("/temperature status"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Omitted"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        // 10. Codestral model inspection shows 0.10 in status
        cfg.ai_provider = "huggingface".into();
        cfg.hf_model = "mistralai/Codestral-22B-v0.1".into();
        match execute(&req("/temperature status"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("0.10"));
                assert!(markdown.contains("code completion"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }
    }

    #[test]
    fn thinking_slash_command_inspection_override_and_reset() {
        let mut cfg = MintConfig::default();
        cfg.ai_provider = "anthropic".into();
        cfg.anthropic_model = "claude-3-7-sonnet".into();

        // 1. Without args: interactive menu
        match execute(&req("/thinking"), &mut cfg) {
            SlashResponse::NeedsChoice { options, .. } => {
                assert!(!options.is_empty());
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }

        // 2. Set effort to High
        match execute(&req("/thinking high"), &mut cfg) {
            SlashResponse::Applied { effects, markdown } => {
                assert!(effects.contains(&SlashEffect::ConfigChanged));
                assert!(effects.contains(&SlashEffect::ThinkingChanged {
                    enabled: true,
                    effort: "high".into()
                }));
                assert!(markdown.contains("High"));
                let (enabled, effort) = cfg.resolved_thinking();
                assert!(enabled);
                assert_eq!(effort, "high");
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }

        // 3. Turn thinking off
        match execute(&req("/thinking off"), &mut cfg) {
            SlashResponse::Applied { effects, .. } => {
                assert!(effects.contains(&SlashEffect::ThinkingChanged {
                    enabled: false,
                    effort: "high".into()
                }));
                let (enabled, _) = cfg.resolved_thinking();
                assert!(!enabled);
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }

        // 4. Status inspection
        match execute(&req("/thinking status"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.to_ascii_uppercase().contains("OFF"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        // 5. Non-native chat model accepts preference with Prompted CoT mode
        cfg.ai_provider = "openai".into();
        cfg.openai_model = "gpt-4o".into();
        match execute(&req("/thinking on"), &mut cfg) {
            SlashResponse::Applied { markdown, .. } => {
                assert!(markdown.contains("Prompted CoT (<think>)"));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }

        // 6. Non-text media model rejects enabling thinking
        cfg.ai_provider = "gemini".into();
        cfg.gemini_model = "nano-banana-pro-preview".into();
        match execute(&req("/thinking on"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Thinking is not available"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }
    }

    #[tokio::test]
    async fn models_slash_command_actions_and_options() {
        let mut cfg = MintConfig::default();
        // 1. /models openrouter offers popular models and action shortcuts
        match execute_async(&req("/models openrouter"), &mut cfg).await {
            SlashResponse::NeedsChoice {
                command, options, ..
            } => {
                assert_eq!(command, "/models openrouter");
                assert!(options.iter().any(|o| o.value == "__action:search"));
                assert!(options.iter().any(|o| o.value == "__action:all"));
                assert!(options.iter().any(|o| o.value == "__action:custom"));
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }

        // 2. /models openrouter __action:all returns all models
        match execute_async(&req("/models openrouter __action:all"), &mut cfg).await {
            SlashResponse::NeedsChoice { title, options, .. } => {
                assert!(title.contains("All openrouter models"));
                assert!(!options.is_empty());
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }

        // 3. /models openrouter __action:search:gpt filters models
        match execute_async(&req("/models openrouter __action:search:gpt"), &mut cfg).await {
            SlashResponse::NeedsChoice { options, .. } => {
                assert!(
                    options
                        .iter()
                        .all(|o| o.value.to_lowercase().contains("gpt"))
                );
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }
    }

    #[test]
    fn steps_slash_command_behavior() {
        let mut cfg = MintConfig::default();
        assert_eq!(cfg.resolved_agent_max_steps(), 40);

        // 1. Bare /steps returns NeedsChoice with presets
        match execute(&req("/steps"), &mut cfg) {
            SlashResponse::NeedsChoice {
                command, options, ..
            } => {
                assert_eq!(command, "/steps");
                assert!(options.iter().any(|o| o.value == "25"));
                assert!(
                    options
                        .iter()
                        .any(|o| o.value == "40" && o.label.contains("(current)"))
                );
                assert!(options.iter().any(|o| o.value == "60"));
                assert!(options.iter().any(|o| o.value == "reset"));
            }
            other => panic!(
                "expected NeedsChoice, got {:?}",
                serde_json::to_value(other)
            ),
        }

        // 2. /steps status returns informative message
        match execute(&req("/steps status"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Agent Step Budget Status"));
                assert!(markdown.contains("40"));
                assert!(markdown.contains("35"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        // 3. /steps 60 sets agent_max_steps to 60 with ConfigChanged effect
        match execute(&req("/steps 60"), &mut cfg) {
            SlashResponse::Applied { markdown, effects } => {
                assert!(markdown.contains("60"));
                assert_eq!(cfg.agent_max_steps, 60);
                assert_eq!(cfg.resolved_agent_max_steps(), 60);
                assert!(effects.contains(&SlashEffect::ConfigChanged));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }

        // 4. Out-of-bounds rejected
        match execute(&req("/steps 5"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("between 10 and 200"));
            }
            other => panic!(
                "expected Error Message, got {:?}",
                serde_json::to_value(other)
            ),
        }

        match execute(&req("/steps 250"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("between 10 and 200"));
            }
            other => panic!(
                "expected Error Message, got {:?}",
                serde_json::to_value(other)
            ),
        }

        // 5. /steps reset reverts back to default 40
        match execute(&req("/steps reset"), &mut cfg) {
            SlashResponse::Applied { markdown, effects } => {
                assert!(markdown.contains("40"));
                assert_eq!(cfg.agent_max_steps, 40);
                assert!(effects.contains(&SlashEffect::ConfigChanged));
            }
            other => panic!("expected Applied, got {:?}", serde_json::to_value(other)),
        }
    }

    #[test]
    fn browser_slash_command_behavior() {
        let mut cfg = MintConfig::default();

        // 1. Bare /browser returns status message
        match execute(&req("/browser"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Browser Automation Status"));
                assert!(markdown.contains("Headless Chromium"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        // 2. /browser status also returns informative message
        match execute(&req("/browser status"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Browser Automation Status"));
                assert!(markdown.contains("mint browser run"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }

        // 3. /browser with invalid subcommand gives usage
        match execute(&req("/browser on"), &mut cfg) {
            SlashResponse::Message { markdown } => {
                assert!(markdown.contains("Usage: `/browser` or `/browser status`"));
            }
            other => panic!("expected Message, got {:?}", serde_json::to_value(other)),
        }
    }
}
