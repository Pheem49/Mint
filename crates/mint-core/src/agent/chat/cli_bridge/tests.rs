//! Unit tests for the unified CLI bridge adapter.

use super::super::cli_subagents::SubagentSpawnEvent;
use super::parser::*;
use super::persistent_agy::*;
use super::prompt::*;
use super::session::*;
use super::tools::*;
use super::*;
use crate::{ChatRole, ContentBlock, MemoryStore};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;

    #[test]
    fn extracts_codex_and_gemini_ndjson_events() {
        let codex_line = r#"{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"Hello from Codex"}}"#;
        assert_eq!(
            extract_cli_json_delta("openai", codex_line).as_deref(),
            Some("Hello from Codex")
        );

        let gemini_line =
            r#"{"type":"message","role":"assistant","content":"Hello from Gemini","delta":true}"#;
        assert_eq!(
            extract_cli_json_delta("gemini", gemini_line).as_deref(),
            Some("Hello from Gemini")
        );

        let claude_line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hello from Claude"}]}}"#;
        assert_eq!(
            extract_cli_json_delta("anthropic", claude_line).as_deref(),
            Some("Hello from Claude")
        );

        let agy_delta = r#"{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"OK"}}"#;
        assert_eq!(
            extract_cli_json_delta("gemini", agy_delta).as_deref(),
            Some("OK")
        );

        let agy_result = r#"{"event":"result","result":{"status":"SUCCESS","response":"OK\n"}}"#;
        assert_eq!(extract_cli_json_delta("gemini", agy_result), None);
    }

    #[test]
    fn formats_cli_prompt_with_system_and_history() {
        let req = ChatRequest {
            message: "ignored when messages present".into(),
            system_instruction: "Be concise.".into(),
            messages: Some(vec![
                crate::ChatMessage::text(ChatRole::User, "Hi"),
                crate::ChatMessage::text(ChatRole::Assistant, "Hello!"),
            ]),
            ..Default::default()
        };
        let (prompt, _temp_images) = format_cli_prompt(&req);
        assert!(prompt.contains("System instructions:\nBe concise."));
        assert!(prompt.contains("[User]\nHi"));
        assert!(prompt.contains("[Assistant]\nHello!"));
    }

    #[test]
    fn formats_cli_prompt_materializes_and_cleans_up_attached_images() {
        let png_uri = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let req = ChatRequest {
            message: String::new(),
            system_instruction: String::new(),
            messages: Some(vec![crate::ChatMessage {
                role: ChatRole::User,
                content: vec![
                    ContentBlock::Text {
                        text: "What is in [Image #1]?".into(),
                    },
                    ContentBlock::Image {
                        data_uri: png_uri.into(),
                    },
                ],
            }]),
            ..Default::default()
        };

        let temp_path = {
            let (prompt, temp_images) = format_cli_prompt(&req);
            assert_eq!(temp_images.paths().len(), 1);
            let p = temp_images.paths()[0].clone();
            assert!(p.exists(), "temp image should exist while guard is alive");
            assert!(prompt.contains(&format!("[Attached Image #1: @{}]", p.display())));
            assert!(prompt.contains("Inspect those image file(s)"));
            p
        };

        assert!(
            !temp_path.exists(),
            "temp image should be cleaned up when TempCliImages drops"
        );
    }

    #[test]
    fn extracts_and_normalizes_agy_tool_events_with_dedup() {
        let mut tracker = CliToolTracker::default();

        let active_1 = r#"{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"replace_file_content","tool_info":{"name":"replace_file_content","parameters":{"TargetFile":"src/components/Navbar.tsx"}}}}"#;
        let evs1 = extract_cli_stream_events("gemini", active_1, &mut tracker);
        assert_eq!(evs1.len(), 1);
        match &evs1[0] {
            CliStreamChunk::ToolStart {
                call_id,
                action,
                input,
            } => {
                assert_eq!(call_id, "agy-step-2");
                assert_eq!(action, "edit_file");
                assert_eq!(
                    input.get("path").and_then(Value::as_str),
                    Some("src/components/Navbar.tsx")
                );
            }
            other => panic!("expected ToolStart, got {other:?}"),
        }

        // Repeated ACTIVE heartbeat for same step_index must be deduplicated
        let evs_dup = extract_cli_stream_events("gemini", active_1, &mut tracker);
        assert!(evs_dup.is_empty());

        let done_1 = r#"{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool","tool_name":"replace_file_content","duration_seconds":0.492,"tool_info":{"name":"replace_file_content","parameters":{"TargetFile":"src/components/Navbar.tsx"}}}}"#;
        let evs2 = extract_cli_stream_events("gemini", done_1, &mut tracker);
        assert_eq!(evs2.len(), 1);
        match &evs2[0] {
            CliStreamChunk::ToolEnd {
                call_id,
                action,
                input,
                success,
                elapsed_ms,
                ..
            } => {
                assert_eq!(call_id, "agy-step-2");
                assert_eq!(action, "edit_file");
                assert_eq!(
                    input.get("path").and_then(Value::as_str),
                    Some("src/components/Navbar.tsx")
                );
                assert!(*success);
                assert_eq!(*elapsed_ms, Some(492));
            }
            other => panic!("expected ToolEnd, got {other:?}"),
        }
    }

    #[test]
    fn extracts_claude_and_codex_tool_events() {
        let mut tracker = CliToolTracker::default();

        // Claude Code CLI tool_use + tool_result
        let claude_use = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"npm run build"}}]}}"#;
        let evs = extract_cli_stream_events("anthropic", claude_use, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolStart { action, input, .. }
            if action == "run_shell" && input.get("command").and_then(Value::as_str) == Some("npm run build")
        ));

        let claude_res = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_1","content":"Build OK","is_error":false}]}}"#;
        let evs = extract_cli_stream_events("anthropic", claude_res, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolEnd { action, result, success: true, .. }
            if action == "run_shell" && result == "Build OK"
        ));

        // Codex CLI file_change
        let codex_edit = r#"{"type":"item.completed","item":{"id":"item_9","type":"file_change","changes":[{"path":"src/App.tsx","kind":"update"}]}}"#;
        let evs = extract_cli_stream_events("openai", codex_edit, &mut tracker);
        assert_eq!(evs.len(), 2); // synthetic ToolStart + ToolEnd
        assert!(matches!(
            &evs[1],
            CliStreamChunk::ToolEnd { action, input, success: true, .. }
            if action == "edit_file" && input.get("path").and_then(Value::as_str) == Some("src/App.tsx")
        ));
    }

    #[test]
    fn snapshots_and_computes_inline_diff_for_agy_path_only_edit() {
        let temp_file =
            std::env::temp_dir().join(format!("mint-cli-diff-test-{}.css", std::process::id()));
        std::fs::write(&temp_file, ".card {\n  aspect-ratio: 1 / 1;\n}\n").unwrap();

        let mut tracker = CliToolTracker::default();
        let active = json!({
            "event": "step_update",
            "step_update": {
                "step_index": 5,
                "state": "ACTIVE",
                "step_type": "tool",
                "tool_name": "edit_file",
                "tool_info": {
                    "name": "edit_file",
                    "parameters": { "Path": temp_file.to_string_lossy() }
                }
            }
        })
        .to_string();
        let start_evs = extract_cli_stream_events("gemini", &active, &mut tracker);
        assert_eq!(start_evs.len(), 1);

        // Simulate agy editing the file on disk between ACTIVE and DONE
        std::fs::write(
            &temp_file,
            ".card {\n  aspect-ratio: 4 / 3;\n  object-fit: cover;\n}\n",
        )
        .unwrap();

        let done = json!({
            "event": "step_update",
            "step_update": {
                "step_index": 5,
                "state": "DONE",
                "step_type": "tool",
                "tool_name": "edit_file",
                "duration_seconds": 0.2,
                "tool_info": {
                    "name": "edit_file",
                    "parameters": { "Path": temp_file.to_string_lossy() }
                }
            }
        })
        .to_string();
        let done_evs = extract_cli_stream_events("gemini", &done, &mut tracker);
        let _ = std::fs::remove_file(&temp_file);

        assert_eq!(done_evs.len(), 1);
        match &done_evs[0] {
            CliStreamChunk::ToolEnd {
                action,
                input,
                result,
                success,
                ..
            } => {
                assert_eq!(action, "edit_file");
                assert!(*success);
                let hunks = input.get("hunks").and_then(Value::as_array).expect("hunks");
                assert_eq!(hunks.len(), 1);
                assert_eq!(
                    hunks[0].get("oldText").and_then(Value::as_str),
                    Some("  aspect-ratio: 1 / 1;")
                );
                assert_eq!(
                    hunks[0].get("newText").and_then(Value::as_str),
                    Some("  aspect-ratio: 4 / 3;\n  object-fit: cover;")
                );
                assert!(result.contains("-  aspect-ratio: 1 / 1;"));
                assert!(result.contains("+  aspect-ratio: 4 / 3;"));
            }
            other => panic!("expected ToolEnd, got {other:?}"),
        }
    }

    #[test]
    fn emits_per_step_thought_for_agy_agent_response_done() {
        let mut tracker = CliToolTracker::default();
        let line = r#"{"event":"step_update","step_update":{"step_index":3,"state":"DONE","step_type":"agent_response","duration_seconds":2.248,"usage":{"input_tokens":1200,"output_tokens":77,"thinking_tokens":49}}}"#;
        let evs = extract_cli_stream_events("gemini", line, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { id, thought, elapsed_ms }
            if id == "agy-thought-3"
                && thought.contains("49 thinking tokens")
                && *elapsed_ms == Some(2248)
        ));
    }

    #[test]
    fn emits_per_step_thoughts_for_claude_codex_and_gemini_cli() {
        let mut tracker = CliToolTracker::default();

        // Claude Code CLI: thinking block followed by tool_use in same assistant turn
        let claude_line = r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Inspecting Navbar.tsx first"},{"type":"tool_use","id":"toolu_9","name":"Read","input":{"file_path":"src/Navbar.tsx"}}]}}"#;
        let evs = extract_cli_stream_events("anthropic", claude_line, &mut tracker);
        assert_eq!(evs.len(), 2);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { id, thought, elapsed_ms }
            if id.starts_with("claude-thought-")
                && thought == "Inspecting Navbar.tsx first"
                && elapsed_ms.is_some()
        ));
        assert!(matches!(
            &evs[1],
            CliStreamChunk::ToolStart { action, .. } if action == "read_file"
        ));

        // Codex CLI: reasoning item
        let codex_reasoning = r#"{"type":"item.completed","item":{"id":"item_r1","type":"reasoning","text":"Checking build output before editing"}}"#;
        let evs = extract_cli_stream_events("openai", codex_reasoning, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { id, thought, .. }
            if id.starts_with("codex-thought-") && thought == "Checking build output before editing"
        ));

        // Gemini CLI: explicit thought event and message with thought=true
        let gemini_thought = r#"{"type":"thought","content":"Comparing CSS grid rules"}"#;
        let evs = extract_cli_stream_events("gemini", gemini_thought, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { id, thought, .. }
            if id.starts_with("gemini-cli-thought-") && thought == "Comparing CSS grid rules"
        ));

        let gemini_msg_thought = r#"{"type":"message","role":"assistant","thought":true,"content":"Planning final verification"}"#;
        let evs = extract_cli_stream_events("gemini", gemini_msg_thought, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ThoughtStep { thought, .. }
            if thought == "Planning final verification"
        ));

        // Gemini CLI tool_use + tool_result
        let gemini_use = r#"{"type":"tool_use","tool_id":"gt_1","tool_name":"read_file","parameters":{"path":"README.md"}}"#;
        let evs = extract_cli_stream_events("gemini", gemini_use, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolStart { call_id, action, .. }
            if call_id == "gt_1" && action == "read_file"
        ));
        let gemini_res = r#"{"type":"tool_result","tool_id":"gt_1","status":"success","output":"file contents"}"#;
        let evs = extract_cli_stream_events("gemini", gemini_res, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolEnd { call_id, result, success: true, .. }
            if call_id == "gt_1" && result == "file contents"
        ));

        // Codex CLI command_execution started + completed
        let codex_cmd_start = r#"{"type":"item.started","item":{"id":"cmd_1","type":"command_execution","command":"npm test"}}"#;
        let evs = extract_cli_stream_events("openai", codex_cmd_start, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolStart { action, .. } if action == "run_shell"
        ));
        let codex_cmd_done = r#"{"type":"item.completed","item":{"id":"cmd_1","type":"command_execution","command":"npm test","exit_code":0,"aggregated_output":"All passed"}}"#;
        let evs = extract_cli_stream_events("openai", codex_cmd_done, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolEnd { action, result, success: true, .. }
            if action == "run_shell" && result.contains("All passed")
        ));

        // Claude CLI tool_result with array-of-blocks content
        let claude_res_arr = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_9","content":[{"type":"text","text":"export function Navbar() {}"}],"is_error":false}]}}"#;
        let evs = extract_cli_stream_events("anthropic", claude_res_arr, &mut tracker);
        assert_eq!(evs.len(), 1);
        assert!(matches!(
            &evs[0],
            CliStreamChunk::ToolEnd { result, success: true, .. }
            if result == "export function Navbar() {}"
        ));
    }

    #[test]
    fn normalize_cli_tool_maps_raster_image_reads_to_view_image_but_keeps_svg_and_line_ranges() {
        let (action, input) = normalize_cli_tool(
            "read_file",
            &json!({ "Path": "/tmp/mint-cli-img-322810-1.png" }),
        );
        assert_eq!(action, "view_image");
        assert_eq!(input["path"], "/tmp/mint-cli-img-322810-1.png");

        let (action_webp, _) =
            normalize_cli_tool("view_file", &json!({ "file_path": "public/hero.WEBP" }));
        assert_eq!(action_webp, "view_image");

        // SVG is editable XML text — must remain read_file
        let (action_svg, _) =
            normalize_cli_tool("read_file", &json!({ "path": "assets/logo.svg" }));
        assert_eq!(action_svg, "read_file");

        // Explicit line ranges stay read_file
        let (action_ranged, _) = normalize_cli_tool(
            "read_file",
            &json!({ "path": "public/hero.png", "start_line": 1, "end_line": 20 }),
        );
        assert_eq!(action_ranged, "read_file");

        // Direct view_image normalizes path key
        let (action_direct, input_direct) =
            normalize_cli_tool("view_image", &json!({ "AbsolutePath": "/tmp/shot.jpg" }));
        assert_eq!(action_direct, "view_image");
        assert_eq!(input_direct["path"], "/tmp/shot.jpg");
    }

    #[test]
    fn cli_usage_tokens_extracts_cached_and_thinking_across_cli_formats() {
        // agy resumed turn: step_update.usage is per-step (input_tokens excludes cache_read_tokens),
        // while result.usage is cumulative across all previous turns (must be ignored once step_update is seen).
        let mut agy = CliUsageTokens::default();
        agy.update_from_json(&json!({
            "event": "step_update",
            "step_update": {
                "usage": {
                    "input_tokens": 2397,
                    "output_tokens": 30,
                    "cache_read_tokens": 19044,
                    "thinking_tokens": 27
                }
            }
        }));
        agy.update_from_json(&json!({
            "event": "step_update",
            "step_update": {
                "usage": {
                    "input_tokens": 103,
                    "output_tokens": 20,
                    "cache_read_tokens": 1000,
                    "thinking_tokens": 13
                }
            }
        }));
        agy.update_from_json(&json!({
            "event": "result",
            "result": {
                "num_turns": 2,
                "usage": {
                    "input_tokens": 23601,
                    "output_tokens": 176,
                    "cache_read_tokens": 20044,
                    "thinking_tokens": 164
                }
            }
        }));
        // Total input = uncached (2397+103=2500) + cached (19044+1000=20044) = 22544
        assert_eq!(agy.input_tokens, Some(22_544));
        assert_eq!(agy.cached_tokens, Some(20_044));
        assert_eq!(agy.output_tokens, Some(50));
        assert_eq!(agy.thinking_tokens, Some(40));

        // agy fallback when only a single result.usage event is emitted (no step_update.usage).
        let mut agy_result_only = CliUsageTokens::default();
        agy_result_only.update_from_json(&json!({
            "event": "result",
            "result": {
                "usage": {
                    "input_tokens": 1200,
                    "cache_read_tokens": 800,
                    "output_tokens": 77,
                    "thinking_tokens": 49
                }
            }
        }));
        assert_eq!(agy_result_only.input_tokens, Some(2000));
        assert_eq!(agy_result_only.cached_tokens, Some(800));
        assert_eq!(agy_result_only.output_tokens, Some(77));
        assert_eq!(agy_result_only.thinking_tokens, Some(49));

        // Claude Code CLI: sums cache_read + cache_creation into total input_tokens
        let mut claude = CliUsageTokens::default();
        claude.update_from_json(&json!({
            "type": "result",
            "usage": {
                "input_tokens": 120,
                "cache_read_input_tokens": 40_000,
                "cache_creation_input_tokens": 500,
                "output_tokens": 310
            }
        }));
        assert_eq!(claude.input_tokens, Some(40_620));
        assert_eq!(claude.output_tokens, Some(310));
        assert_eq!(claude.cached_tokens, Some(40_000));

        // Codex CLI: cached_input_tokens + reasoning_tokens
        let mut codex = CliUsageTokens::default();
        codex.update_from_json(&json!({
            "type": "turn.completed",
            "usage": {
                "input_tokens": 10_000,
                "cached_input_tokens": 7_500,
                "output_tokens": 420,
                "reasoning_tokens": 180
            }
        }));
        assert_eq!(codex.input_tokens, Some(10_000));
        assert_eq!(codex.output_tokens, Some(420));
        assert_eq!(codex.cached_tokens, Some(7_500));
        assert_eq!(codex.thinking_tokens, Some(180));

        // Gemini CLI: stats block
        let mut gemini = CliUsageTokens::default();
        gemini.update_from_json(&json!({
            "type": "result",
            "stats": {
                "input_tokens": 8_000,
                "output_tokens": 300,
                "cached": 5_000,
                "thoughtsTokenCount": 95
            }
        }));
        assert_eq!(gemini.input_tokens, Some(8_000));
        assert_eq!(gemini.output_tokens, Some(300));
        assert_eq!(gemini.cached_tokens, Some(5_000));
        assert_eq!(gemini.thinking_tokens, Some(95));
    }

    #[test]
    fn recovers_diff_when_agy_active_arrives_after_disk_write_in_git_repo() {
        let dir = std::env::temp_dir().join(format!(
            "mint-cli-race-test-{}-{}",
            std::process::id(),
            TEMP_IMAGE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();

        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .expect("git must be installed for test");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);

        let tracked = dir.join("tracked.rs");
        let dirty = dir.join("dirty.rs");
        std::fs::write(&tracked, "fn a() {}\nfn b() {}\n").unwrap();
        std::fs::write(&dirty, "let x = 1;\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);

        // Simulate user's pre-existing uncommitted edit BEFORE the turn starts
        std::fs::write(&dirty, "let x = 1;\n// user pre-turn edit\n").unwrap();

        let mut tracker = CliToolTracker::with_workspace(Some(dir.clone()));

        let make_agy_step = |step_idx: u64, state: &str, tool: &str, path: &Path| {
            json!({
                "event": "step_update",
                "step_update": {
                    "step_index": step_idx,
                    "state": state,
                    "step_type": "tool",
                    "tool_name": tool,
                    "tool_info": {
                        "name": tool,
                        "parameters": { "Path": path.to_string_lossy() }
                    }
                }
            })
            .to_string()
        };

        // 1) New file created via write_file where disk write completes BEFORE ACTIVE arrives
        let new_file = dir.join("Cargo.toml");
        std::fs::write(
            &new_file,
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(1, "ACTIVE", "write_file", &new_file),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(1, "DONE", "write_file", &new_file),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, result, .. } => {
                assert_eq!(
                    input.get("fileContent").and_then(Value::as_str),
                    Some("[package]\nname = \"demo\"\nversion = \"0.1.0\"\n")
                );
                assert!(result.contains("+[package]"));
            }
            other => panic!("expected ToolEnd for new write_file, got {other:?}"),
        }

        // 2) Clean tracked file edited BEFORE ACTIVE arrives -> falls back to HEAD
        std::fs::write(&tracked, "fn a() {}\nfn b() { println!(\"hi\"); }\n").unwrap();
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(2, "ACTIVE", "edit_file", &tracked),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(2, "DONE", "edit_file", &tracked),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, .. } => {
                let hunks = input.get("hunks").and_then(Value::as_array).expect("hunks");
                assert_eq!(hunks.len(), 1);
                assert_eq!(hunks[0]["oldText"], "fn b() {}");
                assert_eq!(hunks[0]["newText"], "fn b() { println!(\"hi\"); }");
            }
            other => panic!("expected ToolEnd for tracked edit_file, got {other:?}"),
        }

        // 3) Second sequential edit to the same tracked file also loses race ->
        //    must diff incrementally against step 2 (not repeat diff from HEAD)
        std::fs::write(
            &tracked,
            "fn a() {}\nfn b() { println!(\"hi\"); }\nfn c() {}\n",
        )
        .unwrap();
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(3, "ACTIVE", "edit_file", &tracked),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(3, "DONE", "edit_file", &tracked),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, .. } => {
                let hunks = input.get("hunks").and_then(Value::as_array).expect("hunks");
                assert_eq!(hunks.len(), 1);
                assert_eq!(hunks[0]["oldText"], "");
                assert_eq!(hunks[0]["newText"], "fn c() {}");
            }
            other => panic!("expected ToolEnd for 2nd tracked edit_file, got {other:?}"),
        }

        // 4) Pre-existing dirty file edited BEFORE ACTIVE arrives ->
        //    must diff against pre-turn snapshot, NOT include user's pre-turn edit
        std::fs::write(&dirty, "let x = 1;\n// user pre-turn edit\nlet y = 2;\n").unwrap();
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(4, "ACTIVE", "edit_file", &dirty),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(4, "DONE", "edit_file", &dirty),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, .. } => {
                let hunks = input.get("hunks").and_then(Value::as_array).expect("hunks");
                assert_eq!(hunks.len(), 1);
                assert_eq!(hunks[0]["oldText"], "");
                assert_eq!(hunks[0]["newText"], "let y = 2;");
            }
            other => panic!("expected ToolEnd for dirty edit_file, got {other:?}"),
        }

        // 5) Real no-op edit on tracked file (content unchanged) -> must NOT fabricate diff
        let _ = extract_cli_stream_events(
            "gemini",
            &make_agy_step(5, "ACTIVE", "edit_file", &tracked),
            &mut tracker,
        );
        let evs = extract_cli_stream_events(
            "gemini",
            &make_agy_step(5, "DONE", "edit_file", &tracked),
            &mut tracker,
        );
        match &evs[0] {
            CliStreamChunk::ToolEnd { input, .. } => {
                assert!(input.get("hunks").is_none());
            }
            other => panic!("expected ToolEnd for no-op edit_file, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_text_buffer_flushes_intermediate_notes_and_keeps_final_reply_clean() {
        // 1) Pre-tool narration + multi-step ThoughtStep + clean final answer
        let mut buf = CliTextBuffer::default();
        assert_eq!(buf.push_delta("Checking Cargo.toml..."), None);
        assert_eq!(
            buf.flush_before_tool().as_deref(),
            Some("Checking Cargo.toml...")
        );
        assert_eq!(buf.push_delta("tsc passed, "), None);
        assert_eq!(buf.push_delta("waiting for cargo test..."), None);
        buf.mark_step_boundary();
        assert_eq!(
            buf.push_delta("All done! Summary here.").as_deref(),
            Some("tsc passed, waiting for cargo test...")
        );
        buf.mark_step_boundary();
        assert_eq!(buf.finish(), "All done! Summary here.");

        // 2) Simple no-tool reply with trailing ThoughtStep must not flush as note
        let mut simple = CliTextBuffer::default();
        assert_eq!(simple.push_delta("Hello world"), None);
        simple.mark_step_boundary();
        assert_eq!(simple.finish(), "Hello world");

        // 3) Turn ending right after a tool falls back to last_flushed text
        let mut tool_last = CliTextBuffer::default();
        assert_eq!(tool_last.push_delta("Running final cleanup"), None);
        assert_eq!(
            tool_last.flush_before_tool().as_deref(),
            Some("Running final cleanup")
        );
        assert_eq!(tool_last.finish(), "Running final cleanup");
    }

    #[test]
    fn parses_agy_subagent_spawn_and_system_message_events() {
        let mut tracker = CliToolTracker::default();

        let init_line = r#"{"event":"init","conversation_id":"parent-conv-1","init":{"model":"gemini-4-hydrogen-low"}}"#;
        let init_evs = extract_cli_stream_events("gemini", init_line, &mut tracker);
        assert_eq!(
            init_evs,
            vec![CliStreamChunk::ParentConversation(
                "parent-conv-1".to_string()
            )]
        );

        let active_line = r#"{"event":"step_update","step_update":{"conversation_id":"parent-conv-1","step_index":2,"state":"ACTIVE","step_type":"subagent","tool_name":"invoke_subagent","subagent_info":{"subagents":[{"type_name":"research","role":"Standards Reviewer","initial_prompt":"Review coding standards"}]}}}"#;
        let active_evs = extract_cli_stream_events("gemini", active_line, &mut tracker);
        assert!(active_evs.iter().any(|ev| matches!(
            ev,
            CliStreamChunk::SubagentSpawn(SubagentSpawnEvent {
                step_index: 2,
                sub_idx: 0,
                role,
                profile,
                task,
                conversation_id: None,
                log_uri: None,
                synchronous_done: None,
            }) if role == "Standards Reviewer"
                && profile == "research"
                && task == "Review coding standards"
        )));

        let done_line = r#"{"event":"step_update","step_update":{"conversation_id":"parent-conv-1","step_index":2,"state":"DONE","step_type":"subagent","tool_name":"invoke_subagent","duration_seconds":0.45,"subagent_info":{"subagents":[{"type_name":"research","role":"Standards Reviewer","initial_prompt":"Review coding standards","conversation_id":"sub-conv-1","log_uri":"file:///tmp/brain/sub-conv-1/.system_generated/logs/transcript.jsonl"}]}}}"#;
        let done_evs = extract_cli_stream_events("gemini", done_line, &mut tracker);
        assert!(done_evs.iter().any(|ev| matches!(
            ev,
            CliStreamChunk::SubagentSpawn(SubagentSpawnEvent {
                step_index: 2,
                sub_idx: 0,
                conversation_id: Some(cid),
                log_uri: Some(uri),
                synchronous_done: None,
                ..
            }) if cid == "sub-conv-1" && uri.ends_with("transcript.jsonl")
        )));

        let sys_line = r#"{"event":"step_update","step_update":{"conversation_id":"parent-conv-1","step_index":5,"state":"DONE","step_type":"system_message","duration_seconds":0.0003}}"#;
        let sys_evs = extract_cli_stream_events("gemini", sys_line, &mut tracker);
        assert!(sys_evs
            .iter()
            .any(|ev| matches!(ev, CliStreamChunk::ParentSystemMessage)));
    }

    #[test]
    fn build_cli_command_passes_plan_mode_flags() {
        let cfg = MintConfig::default();
        let req_plan = ChatRequest {
            plan_mode: true,
            ..Default::default()
        };
        let req_normal = ChatRequest {
            plan_mode: false,
            ..Default::default()
        };

        let (_, _, codex_plan) = build_cli_command("openai", &cfg, &req_plan, "hi").unwrap();
        assert!(codex_plan.windows(2).any(|w| w == ["--sandbox", "read-only"]));
        let (_, _, codex_normal) = build_cli_command("openai", &cfg, &req_normal, "hi").unwrap();
        assert!(!codex_normal.iter().any(|a| a == "--sandbox"));

        let (_, _, claude_plan) = build_cli_command("anthropic", &cfg, &req_plan, "hi").unwrap();
        assert!(claude_plan
            .windows(2)
            .any(|w| w == ["--permission-mode", "plan"]));
        let (_, _, claude_normal) =
            build_cli_command("anthropic", &cfg, &req_normal, "hi").unwrap();
        assert!(!claude_normal.iter().any(|a| a == "--permission-mode"));

        let (bin, _, gem_plan) = build_cli_command("gemini", &cfg, &req_plan, "hi").unwrap();
        if bin == "agy" {
            assert!(gem_plan.windows(2).any(|w| w == ["--mode", "plan"]));
        }
    }

    #[test]
    fn extracts_structured_cli_fatal_errors_without_breaking_tool_failures() {
        let mut tracker = CliToolTracker::default();

        // agy event:error
        let agy_err = extract_cli_stream_events(
            "gemini",
            r#"{"event":"error","error":"Failed to authenticate: OAuth session expired and could not be refreshed"}"#,
            &mut tracker,
        );
        assert_eq!(
            agy_err,
            vec![CliStreamChunk::FatalError(
                "Failed to authenticate: OAuth session expired and could not be refreshed"
                    .to_string()
            )]
        );

        // agy event:result with status=error
        let agy_res_err = extract_cli_stream_events(
            "gemini",
            r#"{"event":"result","status":"error","message":"Rate limit exceeded"}"#,
            &mut tracker,
        );
        assert_eq!(
            agy_res_err,
            vec![CliStreamChunk::FatalError("Rate limit exceeded".to_string())]
        );

        // agy failed tool step is NOT a turn-fatal CLI error
        let agy_tool_fail = extract_cli_stream_events(
            "gemini",
            r#"{"event":"step_update","step_update":{"step_index":3,"state":"ERROR","step_type":"tool","tool_name":"run_command","error":"git push failed"}}"#,
            &mut tracker,
        );
        assert!(
            !agy_tool_fail
                .iter()
                .any(|ev| matches!(ev, CliStreamChunk::FatalError(_)))
        );

        // claude result with is_error:true
        let claude_err = extract_cli_stream_events(
            "anthropic",
            r#"{"type":"result","is_error":true,"result":"Not logged in"}"#,
            &mut tracker,
        );
        assert_eq!(
            claude_err,
            vec![CliStreamChunk::FatalError("Not logged in".to_string())]
        );

        // codex turn.failed
        let codex_err = extract_cli_stream_events(
            "openai",
            r#"{"type":"turn.failed","error":{"message":"Authentication failed"}}"#,
            &mut tracker,
        );
        assert_eq!(
            codex_err,
            vec![CliStreamChunk::FatalError(
                "Authentication failed".to_string()
            )]
        );
    }

    #[test]
    fn format_cli_failure_error_prioritizes_sources_and_adds_auth_hints() {
        let auth_from_stdout = format_cli_failure_error(
            "agy",
            Some(1),
            None,
            "",
            Some("Failed to authenticate: OAuth session expired and could not be refreshed"),
        );
        assert!(auth_from_stdout.contains("CLI 'agy' failed: Failed to authenticate: OAuth session expired"));
        assert!(auth_from_stdout.contains("Antigravity"));

        let claude_auth = format_cli_failure_error(
            "/usr/local/bin/claude",
            Some(1),
            Some("Not logged in"),
            "stderr ignored when fatal_error present",
            None,
        );
        assert!(claude_auth.contains("Not logged in"));
        assert!(claude_auth.contains("claude login"));
        assert!(!claude_auth.contains("stderr ignored"));

        let non_auth = format_cli_failure_error("codex", Some(2), None, "network timeout", None);
        assert_eq!(non_auth, "CLI 'codex' failed: network timeout");

        let bare_exit = format_cli_failure_error("agy", Some(137), None, "", None);
        assert_eq!(bare_exit, "CLI 'agy' failed: exited with status 137");

        let opencode_auth = format_cli_failure_error(
            "/home/user/.opencode/bin/opencode",
            Some(1),
            Some("Unauthorized: invalid token"),
            "",
            None,
        );
        assert!(opencode_auth.contains("Unauthorized: invalid token"));
        assert!(opencode_auth.contains("opencode auth"));
    }

    #[test]
    fn build_cli_command_opencode_handles_model_plan_thinking_and_images() {
        let mut cfg = MintConfig::default();
        cfg.ai_provider = "opencode".into();
        cfg.opencode_model = "opencode/big-pickle".into();
        cfg.thinking_enabled = true;

        let req_normal = ChatRequest {
            message: "hi".into(),
            plan_mode: false,
            ..Default::default()
        };
        let (bin, model, args) = build_cli_command_with_images(
            "opencode",
            &cfg,
            &req_normal,
            "hello",
            &[PathBuf::from("/tmp/img1.png")],
            None,
        )
        .unwrap();
        assert_eq!(bin, "opencode");
        assert_eq!(model, "opencode/big-pickle");
        assert_eq!(
            args,
            vec![
                "run",
                "--format",
                "json",
                "--archived",
                "--thinking",
                "--auto",
                "--model",
                "opencode/big-pickle",
                "--file",
                "/tmp/img1.png",
            ]
        );

        let mut req_plan = ChatRequest {
            message: "plan".into(),
            plan_mode: true,
            thinking_enabled: Some(false),
            ..Default::default()
        };
        cfg.opencode_model.clear();
        let (_, default_model, plan_args) =
            build_cli_command("opencode", &cfg, &req_plan, "inspect").unwrap();
        assert_eq!(default_model, "opencode");
        assert!(plan_args.windows(2).any(|w| w == ["--agent", "plan"]));
        assert!(!plan_args.iter().any(|a| a == "--auto"));
        assert!(!plan_args.iter().any(|a| a == "--thinking"));
        assert!(!plan_args.iter().any(|a| a == "--model"));

        req_plan.thinking_enabled = Some(true);
        let (_, _, thinking_args) =
            build_cli_command("opencode", &cfg, &req_plan, "inspect").unwrap();
        assert!(thinking_args.iter().any(|a| a == "--thinking"));
    }

    #[test]
    fn extract_opencode_stream_events_parses_reasoning_tools_text_usage_and_errors() {
        let mut tracker = CliToolTracker::with_workspace(None);
        let mut usage = CliUsageTokens::default();

        // step_start is ignored silently
        let start_line = r#"{"type":"step_start","timestamp":1797162117670,"sessionID":"ses_1","part":{"id":"prt_1","type":"step-start"}}"#;
        assert!(extract_cli_stream_events("opencode", start_line, &mut tracker).is_empty());

        // tool_use (completed in one shot, OpenCode v2.5.1 shape)
        let tool_line = r#"{"type":"tool_use","timestamp":1797162118397,"sessionID":"ses_1","part":{"partID":"prt_2","type":"tool","id":"call_1","tool":"read","state":{"status":"completed","input":{"path":"/repo/Cargo.toml","limit":1},"output":"1: [workspace]","time":{"start":1797162117764,"end":1797162118397}}}}"#;
        let tool_events = extract_cli_stream_events("opencode", tool_line, &mut tracker);
        assert_eq!(tool_events.len(), 2);
        assert!(matches!(
            &tool_events[0],
            CliStreamChunk::ToolStart { call_id, action, .. }
                if call_id == "call_1" && action == "read_file"
        ));
        assert!(matches!(
            &tool_events[1],
            CliStreamChunk::ToolEnd { call_id, action, success: true, elapsed_ms: Some(633), result, .. }
                if call_id == "call_1" && action == "read_file" && result.contains("[workspace]")
        ));

        // tool_use (edit with filePath/oldString/newString normalizes hunks)
        let edit_line = r#"{"type":"tool_use","part":{"id":"call_2","tool":"edit","state":{"status":"completed","input":{"filePath":"src/lib.rs","oldString":"foo","newString":"bar"},"output":"ok","time":{"start":100,"end":150}}}}"#;
        let edit_events = extract_cli_stream_events("opencode", edit_line, &mut tracker);
        assert!(matches!(
            &edit_events[1],
            CliStreamChunk::ToolEnd { action, input, elapsed_ms: Some(50), .. }
                if action == "edit_file"
                    && input.get("path").and_then(Value::as_str) == Some("src/lib.rs")
                    && input.get("target").and_then(Value::as_str) == Some("foo")
                    && input.get("replacement").and_then(Value::as_str) == Some("bar")
        ));

        // tool_use (error status)
        let err_tool = r#"{"type":"tool_use","part":{"id":"call_3","tool":"bash","state":{"status":"error","input":{"command":"false"},"error":"exit code 1"}}}"#;
        let err_tool_events = extract_cli_stream_events("opencode", err_tool, &mut tracker);
        assert!(matches!(
            &err_tool_events[1],
            CliStreamChunk::ToolEnd { action, success: false, result, .. }
                if action == "run_shell" && result == "exit code 1"
        ));

        // reasoning block with timing
        let reasoning_line = r#"{"type":"reasoning","part":{"id":"prt_3","type":"reasoning","text":"Checking Cargo.toml first.","time":{"start":1000,"end":1323}}}"#;
        let reasoning_events = extract_cli_stream_events("opencode", reasoning_line, &mut tracker);
        assert!(matches!(
            &reasoning_events[0],
            CliStreamChunk::ThoughtStep { thought, elapsed_ms: Some(323), .. }
                if thought == "Checking Cargo.toml first."
        ));

        // text delta
        let text_line = r#"{"type":"text","part":{"id":"prt_4","type":"text","text":"Done!"}}"#;
        assert_eq!(
            extract_cli_stream_events("opencode", text_line, &mut tracker),
            vec![CliStreamChunk::TextDelta("Done!".to_string())]
        );

        // step_finish token accounting across two steps
        let step1 = serde_json::from_str::<Value>(
            r#"{"type":"step_finish","part":{"type":"step-finish","reason":"tool-calls","tokens":{"input":12620,"output":85,"reasoning":0,"cache":{"read":1152,"write":0}}}}"#,
        )
        .unwrap();
        let step2 = serde_json::from_str::<Value>(
            r#"{"type":"step_finish","part":{"type":"step-finish","reason":"stop","tokens":{"input":219,"output":21,"reasoning":21,"cache":{"read":13696,"write":0}}}}"#,
        )
        .unwrap();
        usage.update_from_json(&step1);
        usage.update_from_json(&step2);
        assert_eq!(usage.input_tokens, Some(13915));
        assert_eq!(usage.cached_tokens, Some(13696));
        assert_eq!(usage.output_tokens, Some(106));
        assert_eq!(usage.thinking_tokens, Some(21));

        // fatal error event
        let err_line = r#"{"type":"error","error":{"data":{"message":"Model not found"}}}"#;
        assert_eq!(
            extract_cli_stream_events("opencode", err_line, &mut tracker),
            vec![CliStreamChunk::FatalError("Model not found".to_string())]
        );
    }

    #[test]
    fn intercepts_cli_question_tools_across_all_providers_with_5_option_cap() {
        let mut tracker = CliToolTracker::default();

        // 1. OpenCode `question` tool (even when status == "error" from non-interactive run)
        // with 6 options -> capped to 5, and `multiple: true` -> `multiSelect: true`.
        let opencode_q = r#"{"type":"tool_use","part":{"id":"call_q1","tool":"question","state":{"status":"error","input":{"questions":[{"header":"Crop style","question":"How should covers be displayed?","multiple":true,"options":[{"label":"Option 1","description":"Blurred bg"},{"label":"Option 2"},{"label":"Option 3"},{"label":"Option 4"},{"label":"Option 5"},{"label":"Option 6"}]}]},"error":"This non-interactive run cannot ask the user questions"}}}"#;
        let evs = extract_cli_stream_events("opencode", opencode_q, &mut tracker);
        assert_eq!(evs.len(), 1);
        match &evs[0] {
            CliStreamChunk::AskUserIntercepted(q) => {
                assert_eq!(q.questions.len(), 1);
                let decision: Value =
                    serde_json::from_str(&q.to_mint_ask_user_decision_json()).unwrap();
                assert_eq!(decision["action"], "ask_user");
                assert_eq!(decision["input"]["query"], "How should covers be displayed?");
                assert_eq!(decision["input"]["header"], "Crop style");
                assert_eq!(decision["input"]["multiSelect"], true);
                assert_eq!(decision["input"]["options"].as_array().unwrap().len(), 5);
                assert_eq!(decision["input"]["options"][0]["description"], "Blurred bg");
            }
            other => panic!("expected AskUserIntercepted, got {other:?}"),
        }

        // 2. Claude Code `AskUserQuestion` with multiple sequential questions
        let claude_q = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_1","name":"AskUserQuestion","input":{"questions":[{"header":"Language","question":"Which language?","options":[{"label":"Rust"},{"label":"TypeScript"}]},{"header":"Database","question":"Which DB?","multiSelect":true,"options":[{"label":"SQLite"},{"label":"Postgres"}]}]}}]}}"#;
        let claude_evs = extract_cli_stream_events("anthropic", claude_q, &mut tracker);
        assert_eq!(claude_evs.len(), 1);
        match &claude_evs[0] {
            CliStreamChunk::AskUserIntercepted(q) => {
                assert_eq!(q.questions.len(), 2);
                let decision: Value =
                    serde_json::from_str(&q.to_mint_ask_user_decision_json()).unwrap();
                assert_eq!(decision["action"], "ask_user");
                let qs = decision["input"]["questions"].as_array().unwrap();
                assert_eq!(qs.len(), 2);
                assert_eq!(qs[0]["question"], "Which language?");
                assert_eq!(qs[1]["multiSelect"], true);
            }
            other => panic!("expected AskUserIntercepted, got {other:?}"),
        }

        // 3. Antigravity `agy` `ask_question`
        let agy_q = r#"{"event":"step_update","step_update":{"step_index":3,"state":"ACTIVE","step_type":"tool","tool_name":"ask_question","tool_info":{"name":"ask_question","parameters":{"questions":[{"question":"Pick targets","is_multi_select":true,"options":["CLI","Desktop","Web"]}]}}}}"#;
        let agy_evs = extract_cli_stream_events("gemini", agy_q, &mut tracker);
        assert_eq!(agy_evs.len(), 1);
        assert!(matches!(agy_evs[0], CliStreamChunk::AskUserIntercepted(_)));

        // 4. Codex `request_user_input` with stringified JSON arguments
        let codex_q = r#"{"type":"item.started","item":{"id":"item_q1","type":"function_call","name":"request_user_input","arguments":"{\"question\":\"Proceed with deploy?\",\"options\":[\"Yes\",\"No\"]}"}}"#;
        let codex_evs = extract_cli_stream_events("openai", codex_q, &mut tracker);
        assert_eq!(codex_evs.len(), 1);
        assert!(matches!(codex_evs[0], CliStreamChunk::AskUserIntercepted(_)));
    }

    #[test]
    fn format_cli_prompt_adds_bridge_ask_user_guidance_only_when_enabled() {
        let req_with = ChatRequest {
            message: "Help me".into(),
            system_instruction: "Available tools: read_file, ask_user".into(),
            ..Default::default()
        };
        let (prompt_with, _) = format_cli_prompt(&req_with);
        assert!(prompt_with.contains("Mint CLI Bridge"));
        assert!(prompt_with.contains("AskUserQuestion"));

        let req_without = ChatRequest {
            message: "Hello".into(),
            system_instruction: "Be concise.".into(),
            ..Default::default()
        };
        let (prompt_without, _) = format_cli_prompt(&req_without);
        assert!(!prompt_without.contains("Mint CLI Bridge"));
    }

    #[test]
    fn format_cli_prompt_warns_against_mint_view_image_for_temp_cli_attachments() {
        let tiny_png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let req_agent = ChatRequest {
            message: "Check this screenshot".into(),
            system_instruction: "Return JSON with action: read_file|view_image|finish".into(),
            image_data_uri: Some(tiny_png.into()),
            ..Default::default()
        };
        let (prompt_agent, _temp_agent) = format_cli_prompt(&req_agent);
        assert!(prompt_agent.contains("Do NOT return a Mint `view_image` JSON action"));
        assert!(prompt_agent.contains("native CLI file/image reading tool"));

        let req_plain = ChatRequest {
            message: "Check this screenshot".into(),
            system_instruction: "Be helpful.".into(),
            image_data_uri: Some(tiny_png.into()),
            ..Default::default()
        };
        let (prompt_plain, _temp_plain) = format_cli_prompt(&req_plain);
        assert!(!prompt_plain.contains("Do NOT return a Mint `view_image` JSON action"));
        assert!(prompt_plain.contains("Inspect those image file(s) directly"));
    }

    #[test]
    fn extracts_session_ids_and_builds_resume_commands_for_opencode_claude_codex() {
        assert_eq!(
            extract_cli_session_id("opencode", &json!({"type":"step_start","sessionID":"ses_123"})),
            Some("ses_123".to_string())
        );
        assert_eq!(
            extract_cli_session_id("anthropic", &json!({"type":"system","session_id":"uuid-abc"})),
            Some("uuid-abc".to_string())
        );
        assert_eq!(
            extract_cli_session_id("openai", &json!({"type":"thread.started","thread_id":"thr_9"})),
            Some("thr_9".to_string())
        );
        assert_eq!(
            extract_cli_session_id("gemini", &json!({"event":"init","conversation_id":"agy-conv-1"})),
            Some("agy-conv-1".to_string())
        );
        assert_eq!(
            extract_cli_session_id(
                "gemini",
                &json!({"event":"step_update","step_update":{"conversation_id":"agy-conv-2"}})
            ),
            Some("agy-conv-2".to_string())
        );

        let cfg = MintConfig::default();
        let req = ChatRequest::default();

        let (_, _, oc_args) =
            build_cli_command_with_images("opencode", &cfg, &req, "continue", &[], Some("ses_123"))
                .unwrap();
        assert!(oc_args.windows(2).any(|w| w == ["--session", "ses_123"]));
        assert!(!oc_args.iter().any(|a| a == "continue"));

        let (_, _, claude_args) = build_cli_command_with_images(
            "anthropic",
            &cfg,
            &req,
            "continue",
            &[],
            Some("uuid-abc"),
        )
        .unwrap();
        assert!(claude_args.windows(2).any(|w| w == ["--resume", "uuid-abc"]));
        assert!(claude_args.iter().any(|a| a == "-p"));
        assert!(!claude_args.iter().any(|a| a == "continue"));

        let (_, _, codex_args) =
            build_cli_command_with_images("openai", &cfg, &req, "continue", &[], Some("thr_9"))
                .unwrap();
        assert!(codex_args.windows(2).any(|w| w == ["resume", "thr_9"]));
        assert_eq!(codex_args.last().map(String::as_str), Some("-"));
        assert!(!codex_args.iter().any(|a| a == "continue"));

        if crate::provider_auth::resolve_installed_cli_binary("gemini")
            .map(|(bin, _)| bin)
            .unwrap_or("agy")
            == "agy"
        {
            let (_, _, agy_args) = build_cli_command_with_images(
                "gemini",
                &cfg,
                &req,
                "very long prompt body",
                &[],
                Some("agy-conv-1"),
            )
            .unwrap();
            assert!(agy_args.windows(2).any(|w| w == ["--resume", "agy-conv-1"]));
            assert!(
                !agy_args.iter().any(|a| a == "-p" || a == "very long prompt body"),
                "agy prompt should be passed via stdin, not argv: {agy_args:?}"
            );
        }

        let e2big = std::io::Error::from_raw_os_error(7);
        let e2big_msg = format_cli_spawn_error("agy", "gemini", &e2big);
        assert!(e2big_msg.contains("command-line argument length limit"));
        assert!(!e2big_msg.contains("Install 'agy'"));

        let not_found = std::io::Error::new(std::io::ErrorKind::NotFound, "No such file");
        let nf_msg = format_cli_spawn_error("agy", "gemini", &not_found);
        assert!(nf_msg.contains("Install 'agy' and sign in"));

        // Scoped session keys isolate model/mode/workspace and clear cleanly by chat_id.
        let key_a = CliSessionKey {
            provider: "gemini".into(),
            binary: "agy".into(),
            model: "gemini-helium-medium".into(),
            workspace: "/tmp/ws-a".into(),
            read_only: false,
            chat_id: "ws-hash::chat-resume-test".into(),
        };
        let mut key_b = key_a.clone();
        key_b.read_only = true;
        remember_cli_session_id(&key_a, "cid-a");
        remember_cli_session_id(&key_b, "cid-b");
        assert_eq!(lookup_cli_session_id(&key_a).as_deref(), Some("cid-a"));
        assert_eq!(lookup_cli_session_id(&key_b).as_deref(), Some("cid-b"));
        clear_cli_session_for_chat("chat-resume-test");
        assert_eq!(lookup_cli_session_id(&key_a), None);
        assert_eq!(lookup_cli_session_id(&key_b), None);

        // Resumed prompts with attached images still materialize temp files and bridge guidance.
        let tiny_png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        let req_img = ChatRequest {
            system_instruction: "Return JSON with action: read_file|view_image|finish".into(),
            image_data_uri: Some(tiny_png.into()),
            ..Default::default()
        };
        let (resumed_with_img, temp_imgs) =
            format_resumed_cli_prompt_with_images("New user message", &req_img);
        assert_eq!(temp_imgs.paths().len(), 1);
        assert!(resumed_with_img.contains("New user message"));
        assert!(resumed_with_img.contains("Do NOT return a Mint `view_image` JSON action"));

        let (_, _, claude_args) = build_cli_command_with_images(
            "anthropic",
            &cfg,
            &req,
            "continue",
            &[],
            Some("uuid-abc"),
        )
        .unwrap();
        assert!(claude_args.windows(2).any(|w| w == ["--resume", "uuid-abc"]));

        let (_, _, codex_args) =
            build_cli_command_with_images("openai", &cfg, &req, "continue", &[], Some("thr_9"))
                .unwrap();
        assert!(codex_args.windows(3).any(|w| w == ["exec", "resume", "thr_9"]));
    }

    #[test]
    fn persists_cli_bridge_sessions_across_restart_and_invalidates_on_chat_lifecycle() {
        let dir = std::env::temp_dir().join(format!(
            "mint-cli-bridge-persist-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("memory.sqlite");
        let store = MemoryStore::open(&db_path);

        let key = CliSessionKey {
            provider: "gemini".into(),
            binary: "agy".into(),
            model: "gemini-helium-medium".into(),
            workspace: "/tmp/ws-persist".into(),
            read_only: false,
            chat_id: "ws-hash::chat-persist-1".into(),
        };
        let key_other = CliSessionKey {
            chat_id: "ws-hash::chat-persist-other".into(),
            ..key.clone()
        };

        // 1. Write-through persists to SQLite and survives simulated RAM wipe (restart).
        remember_cli_session_id_with_store(&key, "agy-conv-persisted", Some(&store));
        remember_cli_session_id_with_store(&key_other, "agy-conv-other", Some(&store));
        if let Ok(mut guard) = CLI_BRIDGE_SESSIONS.lock() {
            guard.remove(&key);
            guard.remove(&key_other);
        }
        assert_eq!(lookup_cli_session_id_with_store(&key, None), None);
        assert_eq!(
            lookup_cli_session_id_with_store(&key, Some(&store)).as_deref(),
            Some("agy-conv-persisted")
        );
        // Lookup repopulates RAM cache.
        assert_eq!(
            lookup_cli_session_id_with_store(&key, None).as_deref(),
            Some("agy-conv-persisted")
        );

        // 2. Clearing a single key removes it from both RAM and SQLite.
        clear_cli_session_key_with_store(&key, Some(&store));
        assert_eq!(lookup_cli_session_id_with_store(&key, Some(&store)), None);
        assert_eq!(
            lookup_cli_session_id_with_store(&key_other, Some(&store)).as_deref(),
            Some("agy-conv-other")
        );

        // 3. Clearing interactions or deleting chat session removes matching rows from SQLite.
        remember_cli_session_id_with_store(&key, "agy-conv-v2", Some(&store));
        store.clear_interactions_for_chat("chat-persist-1").unwrap();
        assert_eq!(lookup_cli_session_id_with_store(&key, Some(&store)), None);
        assert_eq!(
            lookup_cli_session_id_with_store(&key_other, Some(&store)).as_deref(),
            Some("agy-conv-other")
        );

        // 4. Truncating interactions removes matching rows from SQLite.
        remember_cli_session_id_with_store(&key, "agy-conv-v3", Some(&store));
        store
            .truncate_interactions_from("chat-persist-1", 0)
            .unwrap();
        assert_eq!(lookup_cli_session_id_with_store(&key, Some(&store)), None);

        // 5. Deleting a chat session removes matching rows from SQLite.
        store
            .ensure_named_chat_session("chat-persist-1", "Test", "conversation")
            .unwrap();
        remember_cli_session_id_with_store(&key, "agy-conv-v4", Some(&store));
        store.delete_chat_session("chat-persist-1").unwrap();
        assert_eq!(lookup_cli_session_id_with_store(&key, Some(&store)), None);
        assert_eq!(
            lookup_cli_session_id_with_store(&key_other, Some(&store)).as_deref(),
            Some("agy-conv-other")
        );

        // Clean up RAM + temp dir.
        clear_cli_session_for_chat_with_store("chat-persist-other", Some(&store));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agy_session_key_is_model_and_effort_agnostic_but_preserves_mode_and_workspace() {
        let mut cfg_a = MintConfig::default();
        cfg_a.gemini_model = "gemini-helium".into();
        cfg_a.thinking_effort = "medium".into();

        let mut cfg_b = cfg_a.clone();
        cfg_b.gemini_model = "gemini-4-hydrogen".into();
        cfg_b.thinking_effort = "high".into();

        let req = ChatRequest {
            chat_id: Some("chat-agy-switch".into()),
            workspace_path: Some("/tmp/ws-switch".into()),
            plan_mode: false,
            ..Default::default()
        };

        if let (Some(key_a), Some(key_b)) = (
            cli_session_cache_key("gemini", &cfg_a, &req),
            cli_session_cache_key("gemini", &cfg_b, &req),
        ) {
            assert_eq!(key_a.binary, "agy");
            assert_eq!(key_a.model, "");
            assert_eq!(key_a, key_b);

            let mut req_plan = req.clone();
            req_plan.plan_mode = true;
            let key_plan = cli_session_cache_key("gemini", &cfg_a, &req_plan).unwrap();
            assert_ne!(key_a, key_plan);

            let mut req_other_ws = req.clone();
            req_other_ws.workspace_path = Some("/tmp/ws-other".into());
            let key_ws = cli_session_cache_key("gemini", &cfg_a, &req_other_ws).unwrap();
            assert_ne!(key_a, key_ws);
        }

        // Other CLI providers (e.g. Claude) still isolate by model.
        let mut claude_a = MintConfig::default();
        claude_a.anthropic_model = "claude-sonnet-5-5".into();
        let mut claude_b = claude_a.clone();
        claude_b.anthropic_model = "claude-opus-5-5".into();
        let k_claude_a = cli_session_cache_key("anthropic", &claude_a, &req).unwrap();
        let k_claude_b = cli_session_cache_key("anthropic", &claude_b, &req).unwrap();
        assert_ne!(k_claude_a, k_claude_b);
    }

    #[test]
    fn formats_persistent_agy_stream_json_input_as_single_ndjson_line() {
        let line = format_agy_stream_json_input("hello\nworld");
        assert!(line.ends_with('\n'));
        assert_eq!(line.matches('\n').count(), 1);
        let parsed: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(parsed["event"], "user");
        assert_eq!(parsed["message"]["role"], "user");
        assert_eq!(parsed["message"]["content"][0]["type"], "text");
        assert_eq!(parsed["message"]["content"][0]["text"], "hello\nworld");
    }

    #[test]
    fn identifies_agy_terminal_events_for_persistent_turns() {
        assert!(is_agy_turn_terminal_event(&json!({"event": "result", "result": {"status": "SUCCESS"}})));
        assert!(is_agy_turn_terminal_event(&json!({"event": "error", "error": "boom"})));
        assert!(!is_agy_turn_terminal_event(&json!({"event": "init", "conversation_id": "abc"})));
        assert!(!is_agy_turn_terminal_event(&json!({"event": "step_update", "step_update": {"state": "DONE"}})));
    }

    #[test]
    fn builds_persistent_agy_args_with_stream_json_io_and_resume() {
        let mut cfg = MintConfig::default();
        cfg.gemini_model = "gemini-helium".into();
        let req = ChatRequest {
            plan_mode: true,
            ..Default::default()
        };
        let (display_model, args) = build_persistent_agy_args(&cfg, &req, Some("agy-conv-99"));
        assert!(!display_model.is_empty());
        assert!(args.windows(2).any(|w| w == ["--input-format", "stream-json"]));
        assert!(args.windows(2).any(|w| w == ["--output-format", "stream-json"]));
        assert!(args.windows(2).any(|w| w == ["--resume", "agy-conv-99"]));
        assert!(args.windows(2).any(|w| w == ["--mode", "plan"]));
    }

    #[test]
    fn parses_cli_compaction_events_across_all_four_providers() {
        let mut tracker = CliToolTracker::default();

        // 1. Claude Code (`anthropic`)
        let claude_start = extract_cli_stream_events(
            "anthropic",
            r#"{"type":"system","subtype":"status","status":"compacting"}"#,
            &mut tracker,
        );
        assert!(matches!(
            claude_start.as_slice(),
            [CliStreamChunk::ContextCompaction { status, .. }] if status == "started"
        ));
        let claude_done = extract_cli_stream_events(
            "anthropic",
            r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":145000}}"#,
            &mut tracker,
        );
        assert!(matches!(
            claude_done.as_slice(),
            [CliStreamChunk::ContextCompaction { status, message }]
                if status == "completed" && message.contains("145000")
        ));

        // 2. Codex (`openai`)
        let codex_start = extract_cli_stream_events(
            "openai",
            r#"{"type":"item.started","item":{"id":"c1","type":"context_compaction"}}"#,
            &mut tracker,
        );
        assert!(matches!(
            codex_start.as_slice(),
            [CliStreamChunk::ContextCompaction { status, .. }] if status == "started"
        ));
        let codex_done = extract_cli_stream_events(
            "openai",
            r#"{"type":"context_compacted"}"#,
            &mut tracker,
        );
        assert!(matches!(
            codex_done.as_slice(),
            [CliStreamChunk::ContextCompaction { status, .. }] if status == "completed"
        ));

        // 3. Antigravity / AGY (`gemini`)
        let agy_start = extract_cli_stream_events(
            "gemini",
            r#"{"event":"step_update","step_update":{"step_index":9,"state":"ACTIVE","step_type":"checkpoint"}}"#,
            &mut tracker,
        );
        assert!(matches!(
            agy_start.as_slice(),
            [CliStreamChunk::ContextCompaction { status, .. }] if status == "started"
        ));
        let agy_done = extract_cli_stream_events(
            "gemini",
            r#"{"event":"step_update","step_update":{"step_index":9,"state":"DONE","step_type":"checkpoint"}}"#,
            &mut tracker,
        );
        assert!(matches!(
            agy_done.as_slice(),
            [CliStreamChunk::ContextCompaction { status, .. }] if status == "completed"
        ));

        // 4. OpenCode (`opencode`)
        let oc_start = extract_cli_stream_events(
            "opencode",
            r#"{"type":"compaction","part":{"type":"compaction","time":{"start":100}}}"#,
            &mut tracker,
        );
        assert!(matches!(
            oc_start.as_slice(),
            [CliStreamChunk::ContextCompaction { status, .. }] if status == "started"
        ));
        let oc_done = extract_cli_stream_events(
            "opencode",
            r#"{"type":"session.compacted"}"#,
            &mut tracker,
        );
        assert!(matches!(
            oc_done.as_slice(),
            [CliStreamChunk::ContextCompaction { status, .. }] if status == "completed"
        ));
    }
