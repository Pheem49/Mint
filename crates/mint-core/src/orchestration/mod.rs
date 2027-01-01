use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use serde_json::Value;
use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

pub mod approvals;
#[cfg(test)]
mod image_regressions;
mod mcp_review;
#[cfg(test)]
mod mod_authoring_regressions;
mod progress_clock;
pub mod reliability;
pub use reliability::{ExecutionEvidence, ExecutionState};
pub mod diagnostics;
pub mod loop_guard;
pub mod trajectory_schema;
pub mod truncation;
pub mod types;
pub use trajectory_schema::{StandardTrajectoryRun, StandardTrajectoryStep, StepTokens};
pub use types::*;
mod repeated_failures;
#[cfg(all(test, unix))]
mod review_regressions;
pub(crate) mod run_control;
use repeated_failures::RepeatedFailures;

use crate::chat::{
    ChatMessage, ChatRole, ChatStreamEvent, ContentBlock, send_background_chat,
    send_chat_with_fallback, stream_chat_events_with_fallback,
};
use crate::code_tools::{
    CodeEdit, apply_code_edits, build_code_patch, list_code_files, propose_code_edits,
    read_code_file, search_code,
};
use crate::config::ToolCallingMode;
use crate::knowledge::KnowledgeStore;
use crate::prompts::tool_catalog::tool_catalog;
use crate::semantic::{index_semantic_code, search_semantic_code};
use crate::symbols::build_symbol_index;
use crate::{
    Capability, ChatError, ChatRequest, ChatResponse, DEFAULT_CONVERSATION_ID, MemoryError,
    MemoryStore, MintConfig, assert_path_capability, classify_shell_command, send_chat,
    stream_chat,
};

pub(crate) const CONTEXT_LIMIT: usize = 15;
/// Per-message cap (in `chars`, not bytes — Thai text is multi-byte UTF-8)
/// applied to each recalled `user_text`/`ai_text` when building the "recent
/// conversation context" injected into a new task's opening system prompt or
/// structured `native_messages`.
/// Sized at 4,000 characters to comfortably accommodate rich code snippets,
/// full multi-line instructions, and Thai conversational text without truncation.
pub(crate) const MAX_CONTEXT_MESSAGE_CHARS: usize = 4000;

mod agent_loop;
mod external_images;
mod request_builder;
mod stream_retry;
pub mod worktree_tasks;

#[allow(unused_imports)]
use agent_loop::{
    COMPACTION_KEEP_RECENT_STEPS, MAX_OBSERVATION_BYTES, MAX_RETAINED_IMAGE_STEPS, dispatch_swarm,
    plan_mode_allows, provider_truncated_response,
};
pub use agent_loop::{orchestrate_agent_loop, scope_system_prompt_override};
pub use request_builder::resolve_github_links;
pub(crate) use request_builder::{build_user_content_blocks, truncate_for_context};
use request_builder::{
    construct_system_prompt, enrich_request, request_chat_id, resolve_agent_config,
};
use stream_retry::*;
pub use worktree_tasks::{
    cancel_worktree_task, discard_worktree_task, get_worktree_task_diff, list_worktree_tasks,
    merge_worktree_task, start_worktree_task,
};

pub async fn orchestrate_chat(
    config: &MintConfig,
    request: &ChatRequest,
) -> Result<ChatResponse, OrchestrationError> {
    let memory = MemoryStore::open_default()?;
    if let Some(workspace) = request
        .workspace_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
    {
        memory.set_chat_session_workspace(&request_chat_id(request), Some(workspace.trim()))?;
    }
    let mut turn = TurnLease::start(&memory, &request_chat_id(request), &request.message).await?;
    let mut resolved_request = request.clone();
    resolved_request.message = resolve_github_links(&request.message, config).await;
    let enriched = enrich_request(config, &memory, &resolved_request)?;
    let response = match send_chat(config, &enriched).await {
        Ok(response) => response,
        Err(error) => {
            turn.fail_with_reason(&error.to_string());
            return Err(error.into());
        }
    };
    turn.complete(&response)?;
    spawn_auto_memory_update(
        config.clone(),
        request.message.clone(),
        response.text.clone(),
        request.workspace_path.clone(),
        request_chat_id(request),
    );
    crate::linked_folders::spawn_linked_folder_note(
        config.clone(),
        request.message.clone(),
        response.text.clone(),
        turn.id,
    );
    Ok(response)
}

pub async fn orchestrate_chat_stream<F>(
    config: &MintConfig,
    request: &ChatRequest,
    on_chunk: F,
) -> Result<ChatResponse, OrchestrationError>
where
    F: FnMut(String),
{
    let memory = MemoryStore::open_default()?;
    if let Some(workspace) = request
        .workspace_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
    {
        memory.set_chat_session_workspace(&request_chat_id(request), Some(workspace.trim()))?;
    }
    let mut turn = TurnLease::start(&memory, &request_chat_id(request), &request.message).await?;
    let mut resolved_request = request.clone();
    resolved_request.message = resolve_github_links(&request.message, config).await;
    let enriched = enrich_request(config, &memory, &resolved_request)?;
    let response = match {
        let mut on_chunk = on_chunk;
        let chat = turn.chat_id.clone();
        let id = turn.id;
        stream_chat(config, &enriched, move |chunk: String| {
            crate::companion::chunk(&chat, id, &chunk);
            on_chunk(chunk);
        })
    }
    .await
    {
        Ok(response) => response,
        Err(error) => {
            turn.fail_with_reason(&error.to_string());
            return Err(error.into());
        }
    };
    turn.complete(&response)?;
    spawn_auto_memory_update(
        config.clone(),
        request.message.clone(),
        response.text.clone(),
        request.workspace_path.clone(),
        request_chat_id(request),
    );
    crate::linked_folders::spawn_linked_folder_note(
        config.clone(),
        request.message.clone(),
        response.text.clone(),
        turn.id,
    );
    Ok(response)
}

pub async fn orchestrate_chat_with_fallback(
    config: &MintConfig,
    request: &ChatRequest,
) -> Result<(ChatResponse, Option<String>), OrchestrationError> {
    let memory = MemoryStore::open_default()?;
    if let Some(workspace) = request
        .workspace_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
    {
        memory.set_chat_session_workspace(&request_chat_id(request), Some(workspace.trim()))?;
    }
    let mut turn = TurnLease::start(&memory, &request_chat_id(request), &request.message).await?;
    let mut resolved_request = request.clone();
    resolved_request.message = resolve_github_links(&request.message, config).await;
    let enriched = enrich_request(config, &memory, &resolved_request)?;
    let (response, fallback) = match send_chat_with_fallback(config, &enriched).await {
        Ok(result) => result,
        Err(error) => {
            turn.fail_with_reason(&error.to_string());
            return Err(error.into());
        }
    };
    turn.complete(&response)?;
    spawn_auto_memory_update(
        config.clone(),
        request.message.clone(),
        response.text.clone(),
        request.workspace_path.clone(),
        request_chat_id(request),
    );
    crate::linked_folders::spawn_linked_folder_note(
        config.clone(),
        request.message.clone(),
        response.text.clone(),
        turn.id,
    );
    Ok((response, fallback))
}

pub async fn orchestrate_chat_stream_with_fallback<F>(
    config: &MintConfig,
    request: &ChatRequest,
    on_chunk: F,
) -> Result<(ChatResponse, Option<String>), OrchestrationError>
where
    F: FnMut(String),
{
    orchestrate_chat_events_with_fallback(config, request, |_| {}, on_chunk).await
}

/// Streams both reasoning (`AgentProgress::ThinkingDelta`) and text chunks for
/// non-agent Chat mode so the UI can display live thinking blocks while waiting.
pub async fn orchestrate_chat_events_with_fallback<P, F>(
    config: &MintConfig,
    request: &ChatRequest,
    mut on_progress: P,
    mut on_chunk: F,
) -> Result<(ChatResponse, Option<String>), OrchestrationError>
where
    P: FnMut(AgentProgress),
    F: FnMut(String),
{
    let memory = MemoryStore::open_default()?;
    if let Some(workspace) = request
        .workspace_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
    {
        memory.set_chat_session_workspace(&request_chat_id(request), Some(workspace.trim()))?;
    }
    let mut turn = TurnLease::start(&memory, &request_chat_id(request), &request.message).await?;
    let mut resolved_request = request.clone();
    resolved_request.message = resolve_github_links(&request.message, config).await;
    let enriched = enrich_request(config, &memory, &resolved_request)?;
    let fast_mode = config
        .extra
        .get("enableFastMode")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let thought_started = std::time::Instant::now();
    let mut external_images = external_images::ExternalImages::new(&enriched);
    let chat = turn.chat_id.clone();
    let id = turn.id;
    let (response, fallback) = match stream_chat_events_with_fallback(config, &enriched, |event| {
        if let Some(artifacts) = external_images.observe(&event) {
            on_progress(artifacts);
        }
        match event {
            ChatStreamEvent::ReasoningDelta { delta } if !fast_mode && !delta.is_empty() => {
                on_progress(AgentProgress::ThinkingDelta {
                    id: "chat-thought".to_owned(),
                    delta,
                    elapsed_ms: thought_started.elapsed().as_millis() as u64,
                    subagent: None,
                });
            }
            ChatStreamEvent::TextDelta { delta } => {
                crate::companion::chunk(&chat, id, &delta);
                on_chunk(delta);
            }
            ChatStreamEvent::ExternalToolStart {
                call_id,
                action,
                input,
                subagent,
            } => {
                on_progress(AgentProgress::ToolStart {
                    call_id: Some(call_id),
                    action,
                    input,
                    subagent,
                });
            }
            ChatStreamEvent::ExternalToolEnd {
                call_id,
                action,
                input,
                result,
                success,
                elapsed_ms,
                subagent,
            } => {
                let status = if success {
                    crate::integrations::mcp_result::ToolStatus::Success
                } else {
                    crate::integrations::mcp_result::ToolStatus::Failed
                };
                on_progress(AgentProgress::ToolEnd {
                    call_id: Some(call_id),
                    elapsed_ms,
                    status: Some(status),
                    action,
                    input,
                    result,
                    subagent,
                });
            }
            ChatStreamEvent::ExternalSubagentStarted {
                subagent,
                profile,
                task,
            } => {
                on_progress(AgentProgress::SubagentStarted {
                    subagent,
                    profile,
                    task,
                    subagent_id: None,
                    background: false,
                });
            }
            ChatStreamEvent::ExternalSubagentFinished {
                subagent,
                status,
                elapsed_ms,
                steps,
                summary_preview,
            } => {
                on_progress(AgentProgress::SubagentFinished {
                    subagent,
                    status,
                    elapsed_ms,
                    steps,
                    summary_preview,
                    subagent_id: None,
                });
            }
            ChatStreamEvent::ExternalStatusNote { text } if !text.trim().is_empty() => {
                on_progress(AgentProgress::Thought {
                    thought: text,
                    subagent: None,
                });
            }
            ChatStreamEvent::ContextCompaction { status, message } => {
                on_progress(AgentProgress::ContextCompaction {
                    subagent: None,
                    status,
                    message,
                });
            }
            _ => {}
        }
    })
    .await
    {
        Ok(result) => result,
        Err(error) => {
            turn.fail_with_reason(&error.to_string());
            return Err(error.into());
        }
    };
    if let Some(artifacts) = external_images.finish(&response.text) {
        on_progress(artifacts);
    }
    turn.complete(&response)?;
    spawn_auto_memory_update(
        config.clone(),
        request.message.clone(),
        response.text.clone(),
        request.workspace_path.clone(),
        request_chat_id(request),
    );
    crate::linked_folders::spawn_linked_folder_note(
        config.clone(),
        request.message.clone(),
        response.text.clone(),
        turn.id,
    );
    Ok((response, fallback))
}

/// Read-only tools whose *outcome* (not just input) identifies a stuck loop:
/// image/page observations and headless-Chrome captures run through the shell.
pub(super) fn is_observation_action(action: &str, command: &str) -> bool {
    if action == "view_image" {
        return true;
    }
    action == "run_shell" && {
        let command = command.to_ascii_lowercase();
        command.contains("chrome") || command.contains("chromium")
    }
}

// Full skill reads must reach the model exactly; other tools keep bounded output.
// Large outputs (> 3,000 chars) are safely offloaded to .mint/scratch/tool_outputs/ when root is available.
pub(crate) fn model_tool_result(root: Option<&Path>, action: &str, result: &str) -> String {
    if action == "read_file" && result.starts_with("[Loaded skill: ") {
        result.to_owned()
    } else {
        truncation::truncate_tool_output(
            root,
            action,
            result,
            truncation::TruncationConfig::default(),
        )
    }
}

pub(super) fn tool_progress_input(root: &Path, decision: &AgentDecision) -> Value {
    let mut input = serde_json::to_value(&decision.input).unwrap_or(Value::Null);
    if decision.action == "read_file"
        && let Some(skill) = crate::skills::skill_for_read_path(root, &decision.input.path)
        && let Some(object) = input.as_object_mut()
    {
        object.insert("skill_name".into(), Value::String(skill.name));
    }
    input
}

/// Truncates `text` to at most `max_chars` characters (not bytes, so this
/// never splits a multi-byte UTF-8 character) for injection into a "recent
/// context" summary. Cheap no-op for the common case of a short message.
mod context_render;
pub mod decision_parsing;
mod memory_skill;
mod tools;
mod verification;
mod workspace_helpers;

use context_render::*;
use decision_parsing::*;
pub use decision_parsing::{SwarmTaskInput, is_dummy_value};
pub(crate) use memory_skill::*;
pub use memory_skill::{
    compile_wiki_inbox, ingest_wiki_source, promote_wiki_inbox_item, run_wiki_lint,
};
pub use tools::execute_mod_requests;
#[cfg(test)]
pub(crate) use tools::execute_tool_from_json;
pub(crate) use tools::execute_tool_outcome_from_json;
use tools::*;
use verification::*;
use workspace_helpers::*;

#[cfg(test)]
#[cfg(test)]
mod tests;

#[cfg(test)]
mod full_skill_result_tests;

#[cfg(all(test, unix))]
mod mcp_outcome_tests;
