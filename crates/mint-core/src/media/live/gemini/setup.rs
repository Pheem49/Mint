//! What Gemini Live is told when a connection opens: model, voice, prompt and tools.

use serde_json::{Value, json};
use std::path::Path;

use super::super::mcp;
use crate::MintConfig;

const DEFAULT_LIVE_MODEL: &str = "gemini-2.5-flash-native-audio-preview-12-2025";
const DEFAULT_LIVE_VOICE: &str = "Puck";

/// The first message on a connection that starts a new server-side conversation.
///
/// `responseModalities` must stay under `generationConfig`: the server rejects it at the
/// top level of `setup`.
pub(super) fn setup_message(
    config: &MintConfig,
    workspace_root: &Path,
    chat_id: &str,
    memory: Option<&crate::MemoryStore>,
) -> Value {
    json!({
        "setup": {
            "model": format!("models/{}", resolve_live_model(config)),
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "speechConfig": {
                    "voiceConfig": {
                        "prebuiltVoiceConfig": { "voiceName": resolve_live_voice(config) }
                    }
                }
            },
            "systemInstruction": {
                "parts": [{
                    "text": build_live_system_instruction(config, workspace_root, chat_id, memory)
                }]
            },
            "tools": [live_tool_declarations(config, workspace_root)],
            "outputAudioTranscription": {},
            "inputAudioTranscription": {},
            // Without compression an audio session ends after about 15 minutes.
            "contextWindowCompression": { "slidingWindow": {} },
            // Asks for resumption handles; `resume_setup` adds one when reconnecting.
            "sessionResumption": {},
            // Default end-of-speech detection cut long utterances into 2-3 turns on a
            // normal breath pause. LOW sensitivity plus a longer silence leaves room.
            "realtimeInputConfig": {
                "automaticActivityDetection": {
                    "startOfSpeechSensitivity": "START_SENSITIVITY_HIGH",
                    "endOfSpeechSensitivity": "END_SENSITIVITY_LOW",
                    "prefixPaddingMs": 200,
                    "silenceDurationMs": 800
                }
            }
        }
    })
}

pub(super) fn resume_setup(setup: &Value, handle: &str) -> Value {
    let mut setup = setup.clone();
    setup["setup"]["sessionResumption"] = json!({ "handle": handle });
    setup
}

pub(super) fn resolve_api_key(config: &MintConfig) -> String {
    if config.api_key.trim().is_empty() {
        std::env::var("GEMINI_API_KEY").unwrap_or_default()
    } else {
        config.api_key.clone()
    }
}

pub(super) fn resolve_live_model(config: &MintConfig) -> String {
    config
        .extra
        .get("geminiLiveModel")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_LIVE_MODEL)
        .to_string()
}

fn resolve_live_voice(config: &MintConfig) -> String {
    config
        .extra
        .get("geminiLiveVoice")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(DEFAULT_LIVE_VOICE)
        .to_string()
}

fn agent_action_fallback_declaration() -> Value {
    json!({
        "name": "agent_action",
        "description": "Fallback action dispatcher: execute one of Mint's built-in actions by specifying its action name and input object.",
        "parameters": {
            "type": "OBJECT",
            "properties": {
                "action": {
                    "type": "STRING",
                    "description": "The action name, e.g. video_trim, video_extract_audio, speech_transcribe, list_files, read_file, run_shell."
                },
                "input": {
                    "type": "OBJECT",
                    "description": "Arguments for the action, e.g. {\"input\": \"...\", \"output\": \"...\", \"start\": 0, \"end\": 10}."
                }
            },
            "required": ["action"]
        }
    })
}

fn live_tool_declarations(config: &MintConfig, workspace_root: &Path) -> Value {
    let catalog = crate::prompts::tool_catalog::tool_catalog(config, false, workspace_root, false);
    let mut declarations: Vec<Value> = catalog
        .into_iter()
        .filter(|tool| {
            !matches!(
                tool.name.as_str(),
                "finish" | "enter_plan_mode" | "exit_plan_mode"
            )
        })
        .map(|tool| {
            json!({
                "name": tool.name,
                "description": tool.description,
                "parameters": crate::chat::gemini_sanitize_schema(&tool.parameters),
            })
        })
        .collect();
    mcp::name_servers(&mut declarations, &mcp::server_names(config));
    declarations.push(agent_action_fallback_declaration());
    json!({ "functionDeclarations": declarations })
}

pub(super) fn resolve_live_tool_call(call: &Value) -> (String, Value) {
    let name = call["name"].as_str().unwrap_or_default();
    if name == "agent_action" {
        let action = call["args"]["action"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let input = call["args"]
            .get("input")
            .cloned()
            .unwrap_or_else(|| json!({}));
        (action, input)
    } else {
        let input = call.get("args").cloned().unwrap_or_else(|| json!({}));
        (name.to_string(), input)
    }
}

const MAX_LIVE_BASE_PROMPT_CHARS: usize = 12_000;
const MAX_LIVE_MEMORY_CONTEXT_CHARS: usize = 6_000;
const MAX_LIVE_SKILLS_CONTEXT_CHARS: usize = 4_000;
const LIVE_VOICE_MODE_OVERRIDE: &str = "LIVE VOICE MODE OVERRIDE:\n- You are in a real-time spoken voice conversation (Gemini Live). Speak naturally and concisely to the user.\n- When the user asks you to perform an action, call the matching tool function directly (e.g. `list_files`, `read_file`, `git_status`, `web_search`, `video_trim`, `run_shell`, etc.) rather than describing the action in words.\n- Do NOT call a `finish` tool — once your tool calls complete (or if no tool is needed), simply speak your final response out loud to the user.";

fn build_live_system_instruction(
    config: &MintConfig,
    workspace_root: &Path,
    chat_id: &str,
    memory_store: Option<&crate::MemoryStore>,
) -> String {
    let user_name = memory_store.and_then(|memory| memory.get_profile("name").ok().flatten());
    let mut base_prompt =
        crate::prompts::agent::build_system_prompt(config, false, true, user_name.as_deref(), None);
    if base_prompt.chars().count() > MAX_LIVE_BASE_PROMPT_CHARS {
        base_prompt = base_prompt
            .chars()
            .take(MAX_LIVE_BASE_PROMPT_CHARS)
            .collect();
    }

    let mut sections = vec![base_prompt.trim().to_string()];
    sections.extend(mcp::instructions(&mcp::server_names(config)));

    if let Some(memory) = memory_store {
        let mut memory_buf = String::new();
        crate::orchestration::append_memory_context(
            &mut memory_buf,
            memory,
            chat_id,
            Some(workspace_root.to_string_lossy().as_ref()),
            None,
            config.semantic_fact_recall,
            true,
        );
        let trimmed_mem = memory_buf.trim();
        if !trimmed_mem.is_empty() {
            let mem_chars: Vec<char> = trimmed_mem.chars().collect();
            let budgeted_mem = if mem_chars.len() > MAX_LIVE_MEMORY_CONTEXT_CHARS {
                // Keep profile/facts at the head and the newest conversation turns at the tail.
                let head_len = 1_500;
                let tail_len = MAX_LIVE_MEMORY_CONTEXT_CHARS.saturating_sub(head_len + 40);
                let head: String = mem_chars[..head_len].iter().collect();
                let tail: String = mem_chars[mem_chars.len() - tail_len..].iter().collect();
                format!("{head}\n...[older turns omitted]...\n{tail}")
            } else {
                trimmed_mem.to_string()
            };
            sections.push(budgeted_mem);
        }
    }

    if let Ok(skills) = crate::skills::learned_skills_context(Some(workspace_root), Some(chat_id)) {
        let trimmed_skills = skills.trim();
        if !trimmed_skills.is_empty() {
            let skill_chars: Vec<char> = trimmed_skills.chars().collect();
            let budgeted_skills = if skill_chars.len() > MAX_LIVE_SKILLS_CONTEXT_CHARS {
                let prefix: String = skill_chars[..MAX_LIVE_SKILLS_CONTEXT_CHARS]
                    .iter()
                    .collect();
                format!("Learned skills:\n{prefix}\n...[truncated]")
            } else {
                format!("Learned skills:\n{trimmed_skills}")
            };
            sections.push(budgeted_skills);
        }
    }

    sections.push(LIVE_VOICE_MODE_OVERRIDE.to_string());
    sections.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_tool_declarations_include_real_catalog_tools_without_unsupported_schema_fields() {
        let config = MintConfig::default();
        let workspace = std::path::Path::new(".");
        let decl = live_tool_declarations(&config, workspace);
        let funcs = decl["functionDeclarations"]
            .as_array()
            .expect("functionDeclarations array");
        let names: Vec<&str> = funcs.iter().filter_map(|f| f["name"].as_str()).collect();

        assert!(
            names.contains(&"list_files"),
            "missing list_files: {names:?}"
        );
        assert!(names.contains(&"read_file"), "missing read_file: {names:?}");
        assert!(
            names.contains(&"git_status"),
            "missing git_status: {names:?}"
        );
        assert!(
            names.contains(&"web_search"),
            "missing web_search: {names:?}"
        );
        assert!(
            names.contains(&"video_trim"),
            "missing video_trim: {names:?}"
        );
        assert!(
            names.contains(&"agent_action"),
            "missing fallback agent_action: {names:?}"
        );
        assert!(
            !names.contains(&"finish"),
            "live voice mode must not expose finish tool"
        );
        assert!(
            !names.contains(&"enter_plan_mode"),
            "live voice mode must not expose enter_plan_mode"
        );
        assert!(
            !names.contains(&"exit_plan_mode"),
            "live voice mode must not expose exit_plan_mode"
        );

        let serialized = serde_json::to_string(&decl).unwrap();
        assert!(
            !serialized.contains("\"additionalProperties\""),
            "Gemini Live tool schemas must strip additionalProperties"
        );
    }

    #[test]
    fn resolve_live_tool_call_handles_both_direct_tools_and_agent_action_wrapper() {
        let direct_call = json!({
            "id": "call-1",
            "name": "read_file",
            "args": { "path": "README.md", "startLine": 1 }
        });
        let (action, input) = resolve_live_tool_call(&direct_call);
        assert_eq!(action, "read_file");
        assert_eq!(input, json!({ "path": "README.md", "startLine": 1 }));

        let wrapped_call = json!({
            "id": "call-2",
            "name": "agent_action",
            "args": {
                "action": "video_trim",
                "input": { "input": "a.mp4", "output": "b.mp4", "start": 0, "end": 5 }
            }
        });
        let (action2, input2) = resolve_live_tool_call(&wrapped_call);
        assert_eq!(action2, "video_trim");
        assert_eq!(
            input2,
            json!({ "input": "a.mp4", "output": "b.mp4", "start": 0, "end": 5 })
        );
    }

    #[test]
    fn build_live_system_instruction_preserves_memory_skills_and_voice_override_under_budget() {
        let db_path = std::env::temp_dir().join(format!(
            "mint-live-sysprompt-test-{}.sqlite3",
            uuid::Uuid::new_v4()
        ));
        let memory = crate::MemoryStore::open(&db_path);
        let workspace = std::path::Path::new("/tmp/mint-live-budget-ws");
        let chat_id = "chat-budget-1";
        let scoped =
            crate::memory::scoped_chat_id(chat_id, Some(workspace.to_string_lossy().as_ref()));

        memory.set_profile("name", "Pheem").unwrap();
        for idx in 0..8 {
            let filler = format!("Turn {idx}: {}", "รายละเอียดระบบเดิม ".repeat(60));
            memory
                .add_interaction_for_chat(&scoped, &filler, &filler, "gemini", "gemini-2.5-flash")
                .unwrap();
        }
        memory
            .add_interaction_for_chat(
                &scoped,
                "โปรเจกต์นี้ใช้พอร์ต 4173 นะ",
                "รับทราบครับ พอร์ต 4173",
                "gemini",
                "gemini-2.5-flash",
            )
            .unwrap();

        let config = MintConfig::default();
        let instruction = build_live_system_instruction(&config, workspace, chat_id, Some(&memory));

        assert!(
            instruction.contains("4173"),
            "memory context must not be truncated out by a long base prompt"
        );
        assert!(
            instruction.contains("LIVE VOICE MODE OVERRIDE:"),
            "voice mode override must always be present"
        );
        assert!(
            instruction
                .trim_end()
                .ends_with("simply speak your final response out loud to the user."),
            "voice mode override must be pinned at the very end of system_instruction"
        );
        assert!(
            instruction.chars().count() <= 24_000,
            "instruction should stay within total 24k char budget, got {}",
            instruction.chars().count()
        );

        let _ = std::fs::remove_file(&db_path);
    }
}
