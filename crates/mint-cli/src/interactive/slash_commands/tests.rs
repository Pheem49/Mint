#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn review_tui_timeout_edit_persists_and_invalid_or_cancel_preserves_it() {
        if std::env::var_os("MINT_TIMEOUT_REVIEW_CHILD").is_none() {
            let dir = std::env::temp_dir().join(format!("mint-tui-timeout-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("config.json");
            let mut cfg = MintConfig::default();
            cfg.extra.insert(
                "mcpServers".into(),
                serde_json::json!({"timer":{"command":"cat"}}),
            );
            std::fs::write(&path, serde_json::to_vec(&cfg).unwrap()).unwrap();
            let output=std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact","interactive::slash_commands::tests::review_tui_timeout_edit_persists_and_invalid_or_cancel_preserves_it","--nocapture"])
                .env("MINT_TIMEOUT_REVIEW_CHILD","1").env("MINT_CONFIG_PATH",&path).output().unwrap();
            std::fs::remove_dir_all(dir).unwrap();
            assert!(
                output.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        struct TimeoutUi {
            answer: Option<String>,
        }
        impl CommandUi for TimeoutUi {
            fn push_notice_str(&mut self, _: &str) {}
            fn push_command_output_str(&mut self, _: &str) {}
            fn set_status(&mut self, _: Vec<String>) {}
            fn clear_status(&mut self) {}
            fn prompt_choice(
                &mut self,
                _: &str,
                _: &str,
                options: &[ChoiceItem],
            ) -> anyhow::Result<Option<usize>> {
                Ok(options.iter().position(|o| o.value == "timeout"))
            }
            fn prompt_text(
                &mut self,
                _: &str,
                _: &str,
                _: Option<&str>,
            ) -> anyhow::Result<Option<String>> {
                Ok(self.answer.take())
            }
            fn prompt_confirm(&mut self, _: &str, _: bool) -> anyhow::Result<bool> {
                Ok(false)
            }
            fn prompt_multi_choice(
                &mut self,
                _: &str,
                _: &str,
                _: &[ChoiceItem],
            ) -> anyhow::Result<Option<Vec<usize>>> {
                Ok(None)
            }
            fn report_error(&mut self, _: &anyhow::Error) {}
        }
        let mut session = InteractiveSession {
            chat_id: mint_core::CHAT_CLI_ID.into(),
            config: mint_core::load_config().unwrap(),
            current_dir: std::env::current_dir().unwrap(),
            fast_mode: false,
            plan_mode: false,
            pending_image: None,
            history: Vec::new(),
            jobs: BackgroundJobs::new(),
            active_coop_room: None,
            active_coop_session: None,
        };
        for value in [1, 300, 3600] {
            mcp_edit_flow(
                &mut session,
                &mut TimeoutUi {
                    answer: Some(value.to_string()),
                },
                "timer",
            );
            assert_eq!(
                session.config.extra["mcpServers"]["timer"]["timeoutSecs"],
                value
            );
            assert_eq!(
                mint_core::load_config().unwrap().extra["mcpServers"]["timer"]["timeoutSecs"],
                value
            );
        }
        let before = std::fs::read(mint_core::config_path().unwrap()).unwrap();
        for answer in [Some("0"), Some("3601"), Some("1.5"), Some("nope"), None] {
            mcp_edit_flow(
                &mut session,
                &mut TimeoutUi {
                    answer: answer.map(str::to_string),
                },
                "timer",
            );
            assert_eq!(
                std::fs::read(mint_core::config_path().unwrap()).unwrap(),
                before
            );
        }
    }

    /// Commands that are dispatched but deliberately left undocumented —
    /// shortcuts for another command's own token, not gaps in `SLASH_COMMANDS`.
    const UNDOCUMENTED_ALIASES: &[&str] =
        &["/coop", "/quit", "/reset", "/searchProvider", "/think"];

    /// Regression guard for the exact bug that motivated `SLASH_COMMANDS`:
    /// `/edit-image`, `/gen-image`, `/shells`, and `/subagent` all worked but
    /// were missing from `/help` (and briefly `/avatar` was missing from the
    /// autocomplete list) because command metadata used to live in two
    /// separate hand-maintained arrays with nothing tying them to the
    /// dispatcher below. This parses `handle_slash_command`'s own source for
    /// every top-level `"/xxx" => ` (and `"/xxx" | "/yyy" => `) match arm and
    /// asserts each token is documented in `SLASH_COMMANDS` — so a new arm
    /// added without a table entry fails `cargo test` instead of silently
    /// shipping undocumented.
    #[test]
    fn dispatcher_tokens_are_documented() {
        let source = include_str!("handlers.rs");
        let arm_re = regex::Regex::new(r#"(?m)^ {8}((?:"/[a-zA-Z-]+"\s*\|?\s*)+)=>"#).unwrap();
        let token_re = regex::Regex::new(r#""(/[a-zA-Z-]+)""#).unwrap();

        let mut dispatcher_tokens = std::collections::BTreeSet::new();
        for arm in arm_re.captures_iter(source) {
            for tok in token_re.captures_iter(&arm[1]) {
                dispatcher_tokens.insert(tok[1].to_string());
            }
        }

        // Sanity check the extraction itself isn't silently matching nothing
        // (e.g. after a reformat that changes indentation).
        assert!(
            dispatcher_tokens.len() > 20,
            "expected to extract dozens of dispatcher tokens, got {}: {:?} — \
             did the match arm indentation or format change?",
            dispatcher_tokens.len(),
            dispatcher_tokens,
        );

        let documented: std::collections::BTreeSet<&str> =
            SLASH_COMMANDS.iter().map(|s| s.token.as_str()).collect();

        let undocumented: Vec<&String> = dispatcher_tokens
            .iter()
            .filter(|t| !UNDOCUMENTED_ALIASES.contains(&t.as_str()))
            .filter(|t| !documented.contains(t.as_str()))
            .collect();

        assert!(
            undocumented.is_empty(),
            "dispatcher handles {undocumented:?} but SLASH_COMMANDS (in commands.rs) has no \
             entry for it — add one, or add it to UNDOCUMENTED_ALIASES if it's a deliberately \
             undocumented shortcut for another command's token.",
        );
    }

    #[tokio::test]
    async fn core_slash_clear_clears_history() {
        let mut session = InteractiveSession {
            chat_id: mint_core::CHAT_CLI_ID.to_string(),
            config: MintConfig::default(),
            current_dir: std::env::current_dir().unwrap(),
            fast_mode: false,
            plan_mode: false,
            pending_image: None,
            active_coop_room: None,
            active_coop_session: None,
            history: vec!["msg1".into(), "msg2".into()],
            jobs: BackgroundJobs::new(),
        };

        let mut ui = MockCommandUi::new();
        let res = handle_slash_command(&mut session, &mut ui, "/clear").await;
        assert!(matches!(res, Some(SlashResult::Handled)));
        assert!(session.history.is_empty());
    }

    #[tokio::test]
    async fn core_slash_fast_mode_toggle() {
        let mut session = InteractiveSession {
            chat_id: mint_core::CHAT_CLI_ID.to_string(),
            config: MintConfig::default(),
            current_dir: std::env::current_dir().unwrap(),
            fast_mode: false,
            plan_mode: false,
            pending_image: None,
            history: Vec::new(),
            jobs: BackgroundJobs::new(),
            active_coop_room: None,
            active_coop_session: None,
        };

        let mut ui = MockCommandUi::new();
        let res = handle_slash_command(&mut session, &mut ui, "/fast on").await;
        assert!(matches!(res, Some(SlashResult::Handled)));
        assert!(session.fast_mode);
    }

    #[tokio::test]
    async fn slash_release_notes_routes_to_push_release_notes() {
        let mut session = InteractiveSession {
            chat_id: mint_core::CHAT_CLI_ID.to_string(),
            config: MintConfig::default(),
            current_dir: std::env::current_dir().unwrap(),
            fast_mode: false,
            plan_mode: false,
            pending_image: None,
            history: Vec::new(),
            jobs: BackgroundJobs::new(),
            active_coop_room: None,
            active_coop_session: None,
        };

        for cmd in [
            "/release-notes",
            "/release_notes",
            "/release-note",
            "/release_note",
        ] {
            let mut ui = MockCommandUi::new();
            let res = handle_slash_command(&mut session, &mut ui, cmd).await;
            assert!(matches!(res, Some(SlashResult::Handled)));
            assert!(
                ui.command_outputs.is_empty(),
                "must not route {cmd} to push_command_output"
            );
            assert_eq!(
                ui.release_notes.len(),
                1,
                "must route {cmd} to push_release_notes"
            );
            assert!(ui.release_notes[0].contains("Release Notes"));
        }
    }

    #[test]
    fn format_plan_meta_parses_timestamp() {
        let p1 = Path::new("/tmp/plans/20261102-182231-my-plan.md");
        assert_eq!(format_plan_meta(p1), "2026-11-02 18:22:31 · my-plan");

        let p2 = Path::new("/tmp/plans/20261102-180001.md");
        assert_eq!(format_plan_meta(p2), "2026-11-02 18:00:01");

        let p3 = Path::new("/tmp/plans/custom-plan.md");
        assert_eq!(format_plan_meta(p3), "custom-plan.md");
    }

    #[tokio::test]
    async fn slash_plan_list_interactive_selection_and_show() {
        let temp = std::env::temp_dir().join(format!("mint-plan-test-{}", std::process::id()));
        let plans_dir = temp.join(".agents").join("plans");
        std::fs::create_dir_all(&plans_dir).unwrap();

        let plan1_content = "# First Plan\n- [ ] Task 1";
        let plan2_content = "# Second Plan\n- [x] Done";
        std::fs::write(plans_dir.join("20261102-180000-plan-one.md"), plan1_content).unwrap();
        std::fs::write(plans_dir.join("20261102-183000-plan-two.md"), plan2_content).unwrap();

        let mut session = InteractiveSession {
            chat_id: mint_core::CHAT_CLI_ID.to_string(),
            config: MintConfig::default(),
            current_dir: temp.clone(),
            fast_mode: false,
            plan_mode: false,
            pending_image: None,
            history: Vec::new(),
            jobs: BackgroundJobs::new(),
            active_coop_room: None,
            active_coop_session: None,
        };

        // 1. /plan list with interactive selection (pick index 0, which is the newest plan2)
        let mut ui = MockCommandUi::new();
        ui.choice_answers.push(Some(0));
        let res = handle_slash_command(&mut session, &mut ui, "/plan list").await;
        assert!(matches!(res, Some(SlashResult::Handled)));
        assert_eq!(ui.plans.len(), 1);
        assert_eq!(ui.plans[0], plan2_content);

        // 2. /plan list 1 directly views the first plan
        let mut ui = MockCommandUi::new();
        let res = handle_slash_command(&mut session, &mut ui, "/plan list 1").await;
        assert!(matches!(res, Some(SlashResult::Handled)));
        assert_eq!(ui.plans.len(), 1);
        assert_eq!(ui.plans[0], plan2_content);

        // 3. /plan show 2 views the second plan
        let mut ui = MockCommandUi::new();
        let res = handle_slash_command(&mut session, &mut ui, "/plan show 2").await;
        assert!(matches!(res, Some(SlashResult::Handled)));
        assert_eq!(ui.plans.len(), 1);
        assert_eq!(ui.plans[0], plan1_content);

        let _ = std::fs::remove_dir_all(temp);
    }

    #[tokio::test]
    async fn slash_voice_stop_is_handled_cleanly() {
        let mut session = InteractiveSession {
            chat_id: mint_core::CHAT_CLI_ID.to_string(),
            config: MintConfig::default(),
            current_dir: std::env::current_dir().unwrap(),
            fast_mode: false,
            plan_mode: false,
            pending_image: None,
            history: Vec::new(),
            jobs: BackgroundJobs::new(),
            active_coop_room: None,
            active_coop_session: None,
        };
        let mut ui = MockCommandUi::new();
        let res = handle_slash_command(&mut session, &mut ui, "/voice stop").await;
        assert!(matches!(res, Some(SlashResult::Handled)));
        assert!(
            ui.notices.iter().any(|n| n.contains("Voice recording")),
            "expected voice notice, got: {:?}",
            ui.notices
        );
    }
}
