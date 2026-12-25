//! NDJSON stream parsing, error extraction, and token usage accounting across provider CLIs.

use std::path::Path;

use serde_json::{Value, json};

use super::super::cli_subagents::{SubagentSpawnEvent, SyncSubagentDone};
use super::tools::{
    CliInterceptedQuestion, CliToolTracker, extract_cli_question_request, normalize_cli_tool,
    summarize_cli_tool_result,
};

/// Parses a single JSON/NDJSON line from a provider CLI into an optional text delta.
pub(crate) fn extract_cli_json_delta(provider: &str, line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        // Plain text fallback for CLIs that output non-JSON lines.
        return Some(format!("{trimmed}\n"));
    };

    match provider {
        "openai" => {
            // Codex CLI `--json` NDJSON format:
            // {"type":"item.completed","item":{"type":"agent_message","text":"..."}}
            // or {"type":"response.output_text.delta","delta":"..."}
            if let Some(delta) = val.get("delta").and_then(Value::as_str) {
                if !delta.is_empty() {
                    return Some(delta.to_string());
                }
            }
            if val.get("type").and_then(Value::as_str) == Some("item.completed") {
                if let Some(item) = val.get("item") {
                    if item.get("type").and_then(Value::as_str) == Some("agent_message") {
                        if let Some(text) = item.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                return Some(text.to_string());
                            }
                        }
                    }
                }
            }
            None
        }
        "gemini" => {
            // Antigravity CLI (`agy -p ... --output-format stream-json`):
            // {"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"..."}}
            if val.get("event").and_then(Value::as_str) == Some("step_update") {
                if let Some(step) = val.get("step_update") {
                    if step.get("step_type").and_then(Value::as_str) == Some("agent_response") {
                        if let Some(delta) = step.get("text_delta").and_then(Value::as_str) {
                            if !delta.is_empty() {
                                return Some(delta.to_string());
                            }
                        }
                    }
                }
                return None;
            }
            // Ignore agy lifecycle/summary events so final text is not duplicated.
            if val.get("event").is_some() {
                return None;
            }

            // Gemini CLI (`gemini -p ... --output-format stream-json`):
            // {"type":"message","role":"assistant","content":"...","delta":true}
            // or {"response":"..."}
            if val.get("type").and_then(Value::as_str) == Some("message")
                && val.get("role").and_then(Value::as_str) == Some("assistant")
            {
                if let Some(content) = val.get("content").and_then(Value::as_str) {
                    if !content.is_empty() {
                        return Some(content.to_string());
                    }
                }
            }
            if let Some(resp) = val.get("response").and_then(Value::as_str) {
                if !resp.is_empty() {
                    return Some(resp.to_string());
                }
            }
            None
        }
        "anthropic" => {
            // Claude Code CLI `--output-format stream-json`:
            // {"type":"assistant","message":{"content":[{"type":"text","text":"..."}]}}
            // or {"type":"result","result":"..."}
            if val.get("type").and_then(Value::as_str) == Some("assistant") {
                if let Some(blocks) = val
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                {
                    let text: String = blocks
                        .iter()
                        .filter_map(|b| b.get("text").and_then(Value::as_str))
                        .collect();
                    if !text.is_empty() {
                        return Some(text);
                    }
                }
            }
            None
        }
        "opencode" => {
            // OpenCode CLI `--format json`:
            // {"type":"text","part":{"text":"..."}}
            if val.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(text) = val
                    .get("part")
                    .and_then(|p| p.get("text"))
                    .and_then(Value::as_str)
                {
                    if !text.is_empty() {
                        return Some(text.to_string());
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// Typed event emitted from the CLI subprocess stdout reader thread to the async
/// stream consumer in [`stream_cli_reply`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CliStreamChunk {
    TextDelta(String),
    ToolStart {
        call_id: String,
        action: String,
        input: Value,
    },
    ToolEnd {
        call_id: String,
        action: String,
        input: Value,
        result: String,
        success: bool,
        elapsed_ms: Option<u64>,
    },
    /// Pictures returned inside a tool result, as data URIs.
    ToolImages {
        call_id: String,
        data_uris: Vec<String>,
    },
    ThoughtStep {
        id: String,
        thought: String,
        elapsed_ms: Option<u64>,
    },
    ParentConversation(String),
    SubagentSpawn(SubagentSpawnEvent),
    ParentSystemMessage,
    AskUserIntercepted(CliInterceptedQuestion),
    ContextCompaction {
        status: String,
        message: String,
    },
    FatalError(String),
}

fn extract_error_text(val: &Value) -> Option<String> {
    for candidate in [
        val.get("error").and_then(Value::as_str),
        val.get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str),
        val.pointer("/error/data/message").and_then(Value::as_str),
        val.pointer("/part/error/message").and_then(Value::as_str),
        val.pointer("/part/error").and_then(Value::as_str),
        val.get("message").and_then(Value::as_str),
        val.get("result").and_then(Value::as_str),
    ] {
        if let Some(text) = candidate.map(str::trim).filter(|s| !s.is_empty()) {
            return Some(text.to_string());
        }
    }
    None
}

fn extract_cli_json_error(provider: &str, val: &Value) -> Option<String> {
    match provider {
        "gemini" => {
            if let Some(ev) = val.get("event").and_then(Value::as_str) {
                if ev.eq_ignore_ascii_case("error") {
                    return extract_error_text(val)
                        .or_else(|| Some("CLI reported an error".to_string()));
                }
                if ev.eq_ignore_ascii_case("result") {
                    let is_err = val.get("is_error").and_then(Value::as_bool) == Some(true)
                        || val.get("status").and_then(Value::as_str).is_some_and(|s| {
                            s.eq_ignore_ascii_case("error") || s.eq_ignore_ascii_case("failed")
                        })
                        || val
                            .get("error")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty());
                    if is_err {
                        return extract_error_text(val)
                            .or_else(|| Some("CLI returned an error result".to_string()));
                    }
                }
                if ev == "step_update" {
                    if let Some(step) = val.get("step_update") {
                        let is_agent_response =
                            step.get("step_type").and_then(Value::as_str) == Some("agent_response");
                        let failed_state =
                            step.get("state").and_then(Value::as_str).is_some_and(|s| {
                                s.eq_ignore_ascii_case("ERROR") || s.eq_ignore_ascii_case("FAILED")
                            });
                        if is_agent_response && failed_state {
                            return extract_error_text(step)
                                .or_else(|| Some("CLI agent response failed".to_string()));
                        }
                    }
                }
            }
            match val.get("type").and_then(Value::as_str) {
                Some("error") => {
                    return extract_error_text(val)
                        .or_else(|| Some("CLI reported an error".to_string()));
                }
                Some("result") => {
                    let is_err = val.get("is_error").and_then(Value::as_bool) == Some(true)
                        || val.get("status").and_then(Value::as_str).is_some_and(|s| {
                            s.eq_ignore_ascii_case("error") || s.eq_ignore_ascii_case("failed")
                        });
                    if is_err {
                        return extract_error_text(val)
                            .or_else(|| Some("CLI returned an error result".to_string()));
                    }
                }
                _ => {}
            }
            None
        }
        "anthropic" => match val.get("type").and_then(Value::as_str) {
            Some("error") => {
                extract_error_text(val).or_else(|| Some("Claude CLI reported an error".to_string()))
            }
            Some("result") if val.get("is_error").and_then(Value::as_bool) == Some(true) => {
                extract_error_text(val)
                    .or_else(|| Some("Claude CLI returned an error result".to_string()))
            }
            _ => None,
        },
        "openai" => match val.get("type").and_then(Value::as_str) {
            Some("error") | Some("turn.failed") => {
                extract_error_text(val).or_else(|| Some("Codex CLI turn failed".to_string()))
            }
            _ => None,
        },
        "opencode" => match val.get("type").and_then(Value::as_str) {
            Some("error") => extract_error_text(val)
                .or_else(|| Some("OpenCode CLI reported an error".to_string())),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn format_cli_failure_error(
    binary: &str,
    exit_code: Option<i32>,
    fatal_error: Option<&str>,
    stderr: &str,
    last_plain_stdout: Option<&str>,
) -> String {
    let detail = fatal_error
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let trimmed = stderr.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        })
        .or_else(|| last_plain_stdout.map(str::trim).filter(|s| !s.is_empty()))
        .map(str::to_string)
        .unwrap_or_else(|| match exit_code {
            Some(code) => format!("exited with status {code}"),
            None => "exited unsuccessfully".to_string(),
        });

    let lower = detail.to_ascii_lowercase();
    let is_auth_error = lower.contains("oauth session expired")
        || lower.contains("failed to authenticate")
        || lower.contains("authentication failed")
        || lower.contains("not logged in")
        || lower.contains("unauthenticated")
        || lower.contains("unauthorized")
        || lower.contains("token expired")
        || lower.contains("login required");

    let hint = if is_auth_error {
        let bin_name = Path::new(binary)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(binary)
            .to_ascii_lowercase();
        match bin_name.as_str() {
            "agy" => {
                " (Sign in again in Antigravity or run 'agy' in a terminal; if another IDE/CLI session refreshed the token concurrently, retrying usually works.)"
            }
            "claude" => " (Run 'claude login' in a terminal to sign in again.)",
            "codex" => " (Run 'codex login' in a terminal to sign in again.)",
            "gemini" => " (Run 'gemini' in a terminal to sign in again.)",
            "opencode" => {
                " (Run 'opencode auth' in a terminal to configure or refresh your provider credentials.)"
            }
            _ => " (Sign in to the CLI again and retry.)",
        }
    } else if crate::orchestration::is_rate_limit_error(&detail) {
        " (Usage or rate limit reached — check /usage or Usage Analytics for reset time, wait for the quota window to reset, or switch model/provider.)"
    } else {
        ""
    };

    format!("CLI '{binary}' failed: {detail}{hint}")
}

/// Parses a single stdout line from a provider CLI into zero or more typed
/// [`CliStreamChunk`] events (text deltas and normalized external tool lifecycle).
/// Collects the pictures inside one tool-result event. Image files the CLI merely
/// opened are left out: `view_image` already covers those.
fn inline_tool_images(
    provider: &str,
    val: &Value,
    tracker: &CliToolTracker,
) -> Vec<CliStreamChunk> {
    let mut results: Vec<(&str, &Value)> = Vec::new();
    let kind = val.get("type").and_then(Value::as_str);
    match (provider, kind) {
        ("anthropic", Some("user")) => {
            let blocks = val.pointer("/message/content").and_then(Value::as_array);
            for block in blocks.into_iter().flatten() {
                if block["type"] == "tool_result"
                    && let Some(call_id) = block["tool_use_id"].as_str()
                {
                    results.push((call_id, &block["content"]));
                }
            }
        }
        ("openai", Some("item.completed")) => {
            if let Some(call_id) = val.pointer("/item/id").and_then(Value::as_str)
                && let Some(content) = val.pointer("/item/result/content")
            {
                results.push((call_id, content));
            }
        }
        ("opencode", Some("tool_use")) => {
            let part = &val["part"];
            let name = part["tool"].as_str().unwrap_or_default();
            if normalize_cli_tool(name, &part["state"]["input"]).0 != "view_image"
                && let Some(call_id) = part["id"].as_str().or_else(|| part["callID"].as_str())
            {
                results.push((call_id, &part["state"]["attachments"]));
            }
        }
        _ => {}
    }
    results
        .into_iter()
        .filter(|(call_id, _)| tracker.pending_action(call_id) != Some("view_image"))
        .filter_map(|(call_id, content)| {
            let data_uris: Vec<String> = content
                .as_array()?
                .iter()
                .filter_map(inline_image_data_uri)
                .collect();
            (!data_uris.is_empty()).then(|| CliStreamChunk::ToolImages {
                call_id: call_id.to_string(),
                data_uris,
            })
        })
        .collect()
}

fn inline_image_data_uri(part: &Value) -> Option<String> {
    // OpenCode attachments are data URIs already.
    if let Some(url) = part["url"].as_str() {
        return url.starts_with("data:image/").then(|| url.to_string());
    }
    if part["type"] != "image" {
        return None;
    }
    // Anthropic nests the data under `source`; MCP keeps it on the block.
    let source = part.get("source").unwrap_or(part);
    let data = source["data"].as_str()?;
    let mime = source["media_type"]
        .as_str()
        .or_else(|| source["mimeType"].as_str())
        .unwrap_or("image/png");
    Some(format!("data:{mime};base64,{data}"))
}

pub(crate) fn extract_cli_stream_events(
    provider: &str,
    line: &str,
    tracker: &mut CliToolTracker,
) -> Vec<CliStreamChunk> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return vec![CliStreamChunk::TextDelta(format!("{trimmed}\n"))];
    };

    if let Some(err) = extract_cli_json_error(provider, &val) {
        return vec![CliStreamChunk::FatalError(err)];
    }

    let mut events = inline_tool_images(provider, &val, tracker);

    match provider {
        "gemini" => {
            // Antigravity CLI (`agy --output-format stream-json`):
            // {"event":"init","conversation_id":"..."}
            if val.get("event").and_then(Value::as_str) == Some("init") {
                if let Some(conv_id) = val.get("conversation_id").and_then(Value::as_str) {
                    if !conv_id.trim().is_empty() {
                        events.push(CliStreamChunk::ParentConversation(conv_id.to_string()));
                    }
                }
                return events;
            }
            // {"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE"|"DONE","step_type":"tool"|"subagent"|"system_message"|"agent_response",...}}
            if val.get("event").and_then(Value::as_str) == Some("step_update") {
                if let Some(step) = val.get("step_update") {
                    if let Some(conv_id) = step.get("conversation_id").and_then(Value::as_str) {
                        if !conv_id.trim().is_empty() {
                            events.push(CliStreamChunk::ParentConversation(conv_id.to_string()));
                        }
                    }
                    match step.get("step_type").and_then(Value::as_str) {
                        Some("subagent") => {
                            let step_idx =
                                step.get("step_index").and_then(Value::as_u64).unwrap_or(0);
                            let tool_name = step
                                .get("tool_name")
                                .and_then(Value::as_str)
                                .unwrap_or("invoke_subagent");
                            let state = step.get("state").and_then(Value::as_str).unwrap_or("");
                            let is_terminal = matches!(
                                state,
                                "DONE" | "COMPLETED" | "ERROR" | "FAILED" | "CANCELLED"
                            );
                            let is_error = matches!(state, "ERROR" | "FAILED" | "CANCELLED")
                                || step.get("error").is_some();
                            let elapsed_ms = step
                                .get("duration_seconds")
                                .and_then(Value::as_f64)
                                .map(|s| (s.max(0.0) * 1000.0).round() as u64);
                            let is_sync_subagent = tool_name == "browser_subagent";

                            if let Some(subagents) = step
                                .get("subagent_info")
                                .and_then(|si| si.get("subagents"))
                                .and_then(Value::as_array)
                                .filter(|arr| !arr.is_empty())
                            {
                                for (sub_idx, sub) in subagents.iter().enumerate() {
                                    let role = sub
                                        .get("role")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let profile = sub
                                        .get("type_name")
                                        .and_then(Value::as_str)
                                        .unwrap_or(tool_name)
                                        .to_string();
                                    let task = sub
                                        .get("initial_prompt")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let conversation_id = sub
                                        .get("conversation_id")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned);
                                    let log_uri = sub
                                        .get("log_uri")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned);
                                    let synchronous_done = if is_error {
                                        let err_msg = step
                                            .get("error")
                                            .and_then(Value::as_str)
                                            .map(str::to_owned);
                                        Some(SyncSubagentDone {
                                            success: false,
                                            elapsed_ms,
                                            summary: err_msg,
                                        })
                                    } else if is_terminal
                                        && (is_sync_subagent
                                            || (conversation_id.is_none() && log_uri.is_none()))
                                    {
                                        let out = step
                                            .get("tool_info")
                                            .and_then(|ti| ti.get("output"))
                                            .and_then(Value::as_str)
                                            .map(str::to_owned);
                                        Some(SyncSubagentDone {
                                            success: true,
                                            elapsed_ms,
                                            summary: out,
                                        })
                                    } else {
                                        None
                                    };
                                    events.push(CliStreamChunk::SubagentSpawn(
                                        SubagentSpawnEvent {
                                            step_index: step_idx,
                                            sub_idx,
                                            role,
                                            profile,
                                            task,
                                            conversation_id,
                                            log_uri,
                                            synchronous_done,
                                        },
                                    ));
                                }
                            } else {
                                // Fallback for `browser_subagent` or subagent steps without `subagent_info.subagents`.
                                let params = step
                                    .get("tool_info")
                                    .and_then(|ti| ti.get("parameters"))
                                    .unwrap_or(&Value::Null);
                                let role = params
                                    .get("Role")
                                    .or_else(|| params.get("TaskName"))
                                    .or_else(|| params.get("role"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(tool_name)
                                    .to_string();
                                let profile = params
                                    .get("TypeName")
                                    .or_else(|| params.get("type_name"))
                                    .and_then(Value::as_str)
                                    .unwrap_or(tool_name)
                                    .to_string();
                                let task = params
                                    .get("Prompt")
                                    .or_else(|| params.get("Task"))
                                    .or_else(|| params.get("prompt"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let synchronous_done = if is_terminal {
                                    let msg = step
                                        .get("error")
                                        .and_then(Value::as_str)
                                        .or_else(|| {
                                            step.get("tool_info")
                                                .and_then(|ti| ti.get("output"))
                                                .and_then(Value::as_str)
                                        })
                                        .map(str::to_owned);
                                    Some(SyncSubagentDone {
                                        success: !is_error,
                                        elapsed_ms,
                                        summary: msg,
                                    })
                                } else {
                                    None
                                };
                                events.push(CliStreamChunk::SubagentSpawn(SubagentSpawnEvent {
                                    step_index: step_idx,
                                    sub_idx: 0,
                                    role,
                                    profile,
                                    task,
                                    conversation_id: None,
                                    log_uri: None,
                                    synchronous_done,
                                }));
                            }
                            return events;
                        }
                        Some("system_message") => {
                            events.push(CliStreamChunk::ParentSystemMessage);
                            return events;
                        }
                        Some("checkpoint")
                        | Some("compact")
                        | Some("compaction")
                        | Some("context_compaction") => {
                            let state = step.get("state").and_then(Value::as_str).unwrap_or("");
                            if matches!(state, "ACTIVE" | "RUNNING" | "PENDING") {
                                events.push(CliStreamChunk::ContextCompaction {
                                    status: "started".into(),
                                    message: "AGY CLI is compacting conversation context".into(),
                                });
                            } else if matches!(state, "DONE" | "COMPLETED") {
                                events.push(CliStreamChunk::ContextCompaction {
                                    status: "completed".into(),
                                    message: "Context compacted by AGY CLI".into(),
                                });
                            }
                            return events;
                        }
                        Some("tool") => {
                            let step_idx =
                                step.get("step_index").and_then(Value::as_u64).unwrap_or(0);
                            let call_id = format!("agy-step-{step_idx}");
                            let raw_name = step
                                .get("tool_name")
                                .and_then(Value::as_str)
                                .or_else(|| {
                                    step.get("tool_info")
                                        .and_then(|ti| ti.get("name"))
                                        .and_then(Value::as_str)
                                })
                                .unwrap_or("cli_tool");
                            let raw_params = step
                                .get("tool_info")
                                .and_then(|ti| ti.get("parameters"))
                                .unwrap_or(&Value::Null);
                            if let Some(question) =
                                extract_cli_question_request(raw_name, raw_params)
                            {
                                events.push(CliStreamChunk::AskUserIntercepted(question));
                                return events;
                            }
                            let (action, input) = normalize_cli_tool(raw_name, raw_params);
                            let state = step.get("state").and_then(Value::as_str).unwrap_or("");
                            match state {
                                "ACTIVE" | "RUNNING" | "PENDING" => {
                                    if let Some(ev) = tracker.start(call_id, action, input) {
                                        events.push(ev);
                                    }
                                }
                                "DONE" | "COMPLETED" | "ERROR" | "FAILED" | "CANCELLED" => {
                                    let success = matches!(state, "DONE" | "COMPLETED")
                                        && step.get("error").is_none();
                                    let elapsed_ms = step
                                        .get("duration_seconds")
                                        .and_then(Value::as_f64)
                                        .map(|s| (s.max(0.0) * 1000.0).round() as u64);
                                    let raw_output =
                                        step.get("error").and_then(Value::as_str).or_else(|| {
                                            step.get("tool_info")
                                                .and_then(|ti| ti.get("output"))
                                                .and_then(Value::as_str)
                                        });
                                    let result = summarize_cli_tool_result(
                                        &action, &input, raw_output, success,
                                    );
                                    events.extend(tracker.finish(
                                        call_id,
                                        Some(action),
                                        Some(input),
                                        result,
                                        success,
                                        elapsed_ms,
                                    ));
                                }
                                _ => {}
                            }
                            return events;
                        }
                        Some("agent_response") => {
                            if let Some(delta) = step.get("text_delta").and_then(Value::as_str) {
                                if !delta.is_empty() {
                                    events.push(CliStreamChunk::TextDelta(delta.to_string()));
                                }
                            }
                            if step.get("state").and_then(Value::as_str) == Some("DONE") {
                                let thinking_tokens = step
                                    .pointer("/usage/thinking_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0);
                                if thinking_tokens > 0 {
                                    let step_idx =
                                        step.get("step_index").and_then(Value::as_u64).unwrap_or(0);
                                    let elapsed_ms = step
                                        .get("duration_seconds")
                                        .and_then(Value::as_f64)
                                        .map(|s| (s.max(0.0) * 1000.0).round() as u64);
                                    events.push(CliStreamChunk::ThoughtStep {
                                        id: format!("agy-thought-{step_idx}"),
                                        thought: format!(
                                            "Internal reasoning: {thinking_tokens} thinking tokens"
                                        ),
                                        elapsed_ms,
                                    });
                                }
                            }
                            return events;
                        }
                        _ => return events,
                    }
                }
                return events;
            }
            if val.get("event").is_some() {
                return events;
            }

            // Gemini CLI (`gemini --output-format stream-json`):
            // {"type":"tool_use","tool_id":"...","tool_name":"...","parameters":{...}}
            // {"type":"tool_result","tool_id":"...","status":"success","output":"..."}
            // {"type":"thought","content":"..."} or {"type":"message","thought":true,"content":"..."}
            match val.get("type").and_then(Value::as_str) {
                Some("thought") => {
                    let text = val
                        .get("content")
                        .or_else(|| val.get("text"))
                        .or_else(|| val.get("thought"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if !text.is_empty() {
                        events.push(tracker.next_thought_step(
                            "gemini-cli",
                            text.to_string(),
                            None,
                        ));
                    }
                    return events;
                }
                Some("message") if val.get("thought").and_then(Value::as_bool) == Some(true) => {
                    let text = val
                        .get("content")
                        .or_else(|| val.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if !text.is_empty() {
                        events.push(tracker.next_thought_step(
                            "gemini-cli",
                            text.to_string(),
                            None,
                        ));
                    }
                    return events;
                }
                Some("tool_use") => {
                    let call_id = val
                        .get("tool_id")
                        .or_else(|| val.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("gemini-tool")
                        .to_string();
                    let raw_name = val
                        .get("tool_name")
                        .or_else(|| val.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("cli_tool");
                    let raw_params = val
                        .get("parameters")
                        .or_else(|| val.get("args"))
                        .unwrap_or(&Value::Null);
                    if let Some(question) = extract_cli_question_request(raw_name, raw_params) {
                        events.push(CliStreamChunk::AskUserIntercepted(question));
                        return events;
                    }
                    let (action, input) = normalize_cli_tool(raw_name, raw_params);
                    if let Some(ev) = tracker.start(call_id, action, input) {
                        events.push(ev);
                    }
                    return events;
                }
                Some("tool_result") => {
                    let call_id = val
                        .get("tool_id")
                        .or_else(|| val.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("gemini-tool")
                        .to_string();
                    let success = val
                        .get("status")
                        .and_then(Value::as_str)
                        .map(|s| {
                            !s.eq_ignore_ascii_case("error") && !s.eq_ignore_ascii_case("failed")
                        })
                        .unwrap_or(true);
                    let raw_output = val.get("output").and_then(Value::as_str);
                    let result = raw_output
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if success {
                                "Completed".to_string()
                            } else {
                                "error: tool failed".to_string()
                            }
                        });
                    events.extend(tracker.finish(call_id, None, None, result, success, None));
                    return events;
                }
                _ => {}
            }
        }
        "anthropic" => {
            // Claude Code CLI (`claude --output-format stream-json --verbose`):
            // system compaction events:
            //   {"type":"system","subtype":"status","status":"compacting"}
            //   {"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto","pre_tokens":...}}
            // assistant content blocks may include {"type":"tool_use","id":"...","name":"...","input":{...}}
            // user content blocks may include {"type":"tool_result","tool_use_id":"...","content":"...","is_error":false}
            match val.get("type").and_then(Value::as_str) {
                Some("system") => {
                    let subtype = val.get("subtype").and_then(Value::as_str).unwrap_or("");
                    if subtype == "status"
                        && val.get("status").and_then(Value::as_str) == Some("compacting")
                    {
                        events.push(CliStreamChunk::ContextCompaction {
                            status: "started".into(),
                            message: "Claude CLI is compacting conversation context".into(),
                        });
                        return events;
                    }
                    if subtype == "compact_boundary" {
                        let pre_tokens = val
                            .pointer("/compact_metadata/pre_tokens")
                            .and_then(Value::as_u64);
                        let trigger = val
                            .pointer("/compact_metadata/trigger")
                            .and_then(Value::as_str)
                            .unwrap_or("auto");
                        let detail = match pre_tokens {
                            Some(n) => format!(
                                "Context compacted by Claude CLI ({trigger}, {n} tokens before compaction)"
                            ),
                            None => format!("Context compacted by Claude CLI ({trigger})"),
                        };
                        events.push(CliStreamChunk::ContextCompaction {
                            status: "completed".into(),
                            message: detail,
                        });
                        return events;
                    }
                }
                Some("assistant") => {
                    if let Some(blocks) = val
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(Value::as_array)
                    {
                        for block in blocks {
                            match block.get("type").and_then(Value::as_str) {
                                Some("thinking") => {
                                    let text = block
                                        .get("thinking")
                                        .or_else(|| block.get("text"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .trim();
                                    if !text.is_empty() {
                                        events.push(tracker.next_thought_step(
                                            "claude",
                                            text.to_string(),
                                            None,
                                        ));
                                    }
                                }
                                Some("tool_use") => {
                                    let call_id = block
                                        .get("id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("claude-tool")
                                        .to_string();
                                    let raw_name = block
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or("cli_tool");
                                    let raw_input = block.get("input").unwrap_or(&Value::Null);
                                    if let Some(question) =
                                        extract_cli_question_request(raw_name, raw_input)
                                    {
                                        events.push(CliStreamChunk::AskUserIntercepted(question));
                                        return events;
                                    }
                                    let (action, input) = normalize_cli_tool(raw_name, raw_input);
                                    if let Some(ev) = tracker.start(call_id, action, input) {
                                        events.push(ev);
                                    }
                                }
                                Some("text") | None => {
                                    if let Some(text) = block.get("text").and_then(Value::as_str) {
                                        if !text.is_empty() {
                                            events
                                                .push(CliStreamChunk::TextDelta(text.to_string()));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    return events;
                }
                Some("user") => {
                    if let Some(blocks) = val
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(Value::as_array)
                    {
                        for block in blocks {
                            if block.get("type").and_then(Value::as_str) == Some("tool_result") {
                                let call_id = block
                                    .get("tool_use_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("claude-tool")
                                    .to_string();
                                let success = !block
                                    .get("is_error")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let raw_output: Option<String> =
                                    block.get("content").and_then(|c| {
                                        if let Some(s) = c.as_str() {
                                            Some(s.to_string())
                                        } else if let Some(arr) = c.as_array() {
                                            let joined = arr
                                                .iter()
                                                .filter_map(|part| {
                                                    part.get("text")
                                                        .and_then(Value::as_str)
                                                        .or_else(|| part.as_str())
                                                })
                                                .collect::<Vec<_>>()
                                                .join("\n");
                                            if joined.trim().is_empty() {
                                                None
                                            } else {
                                                Some(joined)
                                            }
                                        } else {
                                            None
                                        }
                                    });
                                let result = raw_output
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string)
                                    .unwrap_or_else(|| {
                                        if success {
                                            "Completed".to_string()
                                        } else {
                                            "error: tool failed".to_string()
                                        }
                                    });
                                events.extend(
                                    tracker.finish(call_id, None, None, result, success, None),
                                );
                            }
                        }
                    }
                    return events;
                }
                _ => {}
            }
        }
        "openai" => {
            // Codex CLI (`codex exec --json`):
            // {"type":"item.started","item":{"id":"...","type":"command_execution","command":"..."}}
            // {"type":"item.completed","item":{"id":"...","type":"command_execution","command":"...","exit_code":0,"aggregated_output":"..."}}
            // {"type":"item.completed","item":{"id":"...","type":"file_change","changes":[{"path":"...","kind":"update"|"add"}]}}
            let ev_type = val.get("type").and_then(Value::as_str);
            match ev_type {
                Some("turn.compacting" | "context_compacting" | "compaction.started") => {
                    events.push(CliStreamChunk::ContextCompaction {
                        status: "started".into(),
                        message: "Codex CLI is compacting conversation context".into(),
                    });
                    return events;
                }
                Some(
                    "context_compacted" | "turn.compacted" | "compaction.completed" | "compacted",
                ) => {
                    events.push(CliStreamChunk::ContextCompaction {
                        status: "completed".into(),
                        message: "Context compacted by Codex CLI".into(),
                    });
                    return events;
                }
                _ => {}
            }
            if let Some(item) = val.get("item") {
                let item_type = item.get("type").and_then(Value::as_str);
                if matches!(item_type, Some("compaction" | "context_compaction")) {
                    if ev_type == Some("item.started") {
                        events.push(CliStreamChunk::ContextCompaction {
                            status: "started".into(),
                            message: "Codex CLI is compacting conversation context".into(),
                        });
                    } else if ev_type == Some("item.completed") {
                        events.push(CliStreamChunk::ContextCompaction {
                            status: "completed".into(),
                            message: "Context compacted by Codex CLI".into(),
                        });
                    }
                    return events;
                }
                let item_id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or("codex-item")
                    .to_string();
                if ev_type == Some("item.completed") && item_type == Some("reasoning") {
                    let text = item
                        .get("text")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .or_else(|| {
                            item.get("summary")
                                .and_then(Value::as_array)
                                .map(|parts| {
                                    parts
                                        .iter()
                                        .filter_map(|p| {
                                            p.get("text")
                                                .and_then(Value::as_str)
                                                .or_else(|| p.as_str())
                                        })
                                        .collect::<Vec<_>>()
                                        .join("\n")
                                        .trim()
                                        .to_string()
                                })
                                .filter(|s| !s.is_empty())
                        });
                    if let Some(thought) = text {
                        events.push(tracker.next_thought_step("codex", thought, None));
                    }
                    return events;
                }
                if ev_type == Some("item.started") || ev_type == Some("item.completed") {
                    let candidate_name = item
                        .get("tool")
                        .or_else(|| item.get("name"))
                        .or_else(|| item.get("type"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let candidate_input = item
                        .get("arguments")
                        .or_else(|| item.get("input"))
                        .or_else(|| item.get("parameters"))
                        .unwrap_or(item);
                    if let Some(question) =
                        extract_cli_question_request(candidate_name, candidate_input)
                    {
                        events.push(CliStreamChunk::AskUserIntercepted(question));
                        return events;
                    }
                }
                if ev_type == Some("item.started") && item_type == Some("command_execution") {
                    let (action, input) = normalize_cli_tool("command_execution", item);
                    if let Some(ev) = tracker.start(item_id, action, input) {
                        events.push(ev);
                    }
                    return events;
                }
                if ev_type == Some("item.completed") && item_type == Some("command_execution") {
                    let (action, input) = normalize_cli_tool("command_execution", item);
                    let exit_code = item.get("exit_code").and_then(Value::as_i64).unwrap_or(0);
                    let success = exit_code == 0;
                    let output = item
                        .get("aggregated_output")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let result = if output.trim().is_empty() {
                        format!("exit: {exit_code}")
                    } else {
                        format!("exit: {exit_code}\n{}", output.trim())
                    };
                    events.extend(tracker.finish(
                        item_id,
                        Some(action),
                        Some(input),
                        result,
                        success,
                        None,
                    ));
                    return events;
                }
                if ev_type == Some("item.completed") && item_type == Some("file_change") {
                    if let Some(changes) = item.get("changes").and_then(Value::as_array) {
                        for (idx, change) in changes.iter().enumerate() {
                            if let Some(path) = change.get("path").and_then(Value::as_str) {
                                let kind = change
                                    .get("kind")
                                    .and_then(Value::as_str)
                                    .unwrap_or("update");
                                let action = if kind.eq_ignore_ascii_case("add")
                                    || kind.eq_ignore_ascii_case("create")
                                {
                                    "write_file".to_string()
                                } else {
                                    "edit_file".to_string()
                                };
                                let input = json!({ "path": path });
                                let cid = format!("{item_id}-{idx}");
                                let result = summarize_cli_tool_result(&action, &input, None, true);
                                events.extend(tracker.finish(
                                    cid,
                                    Some(action),
                                    Some(input),
                                    result,
                                    true,
                                    None,
                                ));
                            }
                        }
                    }
                    return events;
                }
            }
        }
        "opencode" => {
            // OpenCode CLI (`opencode run --format json --thinking`):
            // {"type":"reasoning","part":{"type":"reasoning","text":"...","time":{"start":...,"end":...}}}
            // {"type":"tool_use","part":{"id":"call_...","tool":"read","state":{"status":"completed","input":{...},"output":"...","time":{"start":...,"end":...}}}}
            // {"type":"text","part":{"type":"text","text":"..."}}
            // {"type":"step_start"|"step_finish","part":{...}}
            match val.get("type").and_then(Value::as_str) {
                Some("compaction" | "compaction.started") => {
                    let is_done = val
                        .pointer("/part/state/status")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case("completed"))
                        || val.pointer("/part/time/end").is_some();
                    events.push(CliStreamChunk::ContextCompaction {
                        status: if is_done { "completed" } else { "started" }.into(),
                        message: if is_done {
                            "Context compacted by OpenCode CLI"
                        } else {
                            "OpenCode CLI is compacting conversation context"
                        }
                        .into(),
                    });
                    return events;
                }
                Some("session.compacted" | "compaction.completed") => {
                    events.push(CliStreamChunk::ContextCompaction {
                        status: "completed".into(),
                        message: "Context compacted by OpenCode CLI".into(),
                    });
                    return events;
                }
                Some("reasoning") => {
                    if let Some(part) = val.get("part") {
                        let text = part
                            .get("text")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        if !text.is_empty() {
                            let elapsed_ms = part.get("time").and_then(|t| {
                                let start = t.get("start").and_then(Value::as_u64)?;
                                let end = t.get("end").and_then(Value::as_u64)?;
                                Some(end.saturating_sub(start))
                            });
                            events.push(tracker.next_thought_step(
                                "opencode",
                                text.to_string(),
                                elapsed_ms,
                            ));
                        }
                    }
                    return events;
                }
                Some("tool_use") => {
                    if let Some(part) = val.get("part") {
                        let call_id = part
                            .get("id")
                            .or_else(|| part.get("callID"))
                            .or_else(|| part.get("partID"))
                            .and_then(Value::as_str)
                            .unwrap_or("opencode-tool")
                            .to_string();
                        let raw_name = part
                            .get("tool")
                            .or_else(|| part.get("name"))
                            .and_then(Value::as_str)
                            .unwrap_or("cli_tool");
                        let state = part.get("state");
                        let status = state
                            .and_then(|s| s.get("status"))
                            .and_then(Value::as_str)
                            .unwrap_or("completed");
                        let raw_input = state.and_then(|s| s.get("input")).unwrap_or(&Value::Null);
                        if let Some(question) = extract_cli_question_request(raw_name, raw_input) {
                            events.push(CliStreamChunk::AskUserIntercepted(question));
                            return events;
                        }
                        let (action, input) = normalize_cli_tool(raw_name, raw_input);

                        match status.to_ascii_lowercase().as_str() {
                            "pending" | "running" | "in_progress" => {
                                if let Some(ev) = tracker.start(call_id, action, input) {
                                    events.push(ev);
                                }
                            }
                            "completed" | "done" | "error" | "failed" | "cancelled" => {
                                let success = matches!(
                                    status.to_ascii_lowercase().as_str(),
                                    "completed" | "done"
                                ) && state.and_then(|s| s.get("error")).is_none();
                                let elapsed_ms = state.and_then(|s| s.get("time")).and_then(|t| {
                                    let start = t.get("start").and_then(Value::as_u64)?;
                                    let end = t.get("end").and_then(Value::as_u64)?;
                                    Some(end.saturating_sub(start))
                                });
                                let raw_output = state
                                    .and_then(|s| s.get("error").and_then(Value::as_str))
                                    .or_else(|| {
                                        state.and_then(|s| s.get("output").and_then(Value::as_str))
                                    });
                                let result =
                                    summarize_cli_tool_result(&action, &input, raw_output, success);
                                events.extend(tracker.finish(
                                    call_id,
                                    Some(action),
                                    Some(input),
                                    result,
                                    success,
                                    elapsed_ms,
                                ));
                            }
                            _ => {}
                        }
                    }
                    return events;
                }
                Some("step_start") | Some("step_finish") => {
                    return events;
                }
                _ => {}
            }
        }
        _ => {}
    }

    if let Some(delta) = extract_cli_json_delta(provider, line) {
        events.push(CliStreamChunk::TextDelta(delta));
    }
    events
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct CliUsageTokens {
    pub(super) input_tokens: Option<u32>,
    pub(super) output_tokens: Option<u32>,
    pub(super) cached_tokens: Option<u32>,
    pub(super) thinking_tokens: Option<u32>,
    /// True once an `agy` `step_update` event with `usage` has been accumulated
    /// for this invocation. `agy`'s final `result.usage` is cumulative across
    /// all resumed turns in the conversation (`num_turns > 1`), so ignoring it
    /// when step-level usage was already seen prevents quadratic double-counting.
    saw_agy_step_usage: bool,
}

impl CliUsageTokens {
    pub(super) fn update_from_json(&mut self, val: &Value) {
        // OpenCode CLI emits per-step token accounting under `part.tokens`:
        // {"type":"step_finish","part":{"tokens":{"input":219,"output":21,"reasoning":21,"cache":{"read":13696,"write":0}}}}
        if let Some(oc_tokens) = val.pointer("/part/tokens") {
            let cache_read = oc_tokens.pointer("/cache/read").and_then(Value::as_u64);
            let cache_write = oc_tokens.pointer("/cache/write").and_then(Value::as_u64);
            if let Some(cr) = cache_read {
                if cr > 0 || self.cached_tokens.is_none() {
                    self.cached_tokens = Some(cr.min(u32::MAX as u64) as u32);
                }
            }
            let total_input = [
                oc_tokens.get("input").and_then(Value::as_u64),
                cache_read,
                cache_write,
            ]
            .into_iter()
            .flatten()
            .reduce(u64::saturating_add);
            if let Some(i) = total_input {
                self.input_tokens = Some(i.min(u32::MAX as u64) as u32);
            }
            if let Some(o) = oc_tokens.get("output").and_then(Value::as_u64) {
                let prev = self.output_tokens.unwrap_or(0) as u64;
                self.output_tokens = Some(prev.saturating_add(o).min(u32::MAX as u64) as u32);
            }
            if let Some(r) = oc_tokens.get("reasoning").and_then(Value::as_u64) {
                if r > 0 {
                    let prev = self.thinking_tokens.unwrap_or(0) as u64;
                    self.thinking_tokens = Some(prev.saturating_add(r).min(u32::MAX as u64) as u32);
                }
            }
            return;
        }

        // Antigravity CLI (`agy --output-format stream-json`) emits per-step usage
        // on `step_update.usage` (for THIS invocation only, where `input_tokens`
        // excludes `cache_read_tokens`) and cumulative conversation-wide usage on
        // `result.usage` (summing all previous `--resume` turns). Accumulate
        // `step_update.usage` and skip `result.usage` once step usage is seen.
        if val.get("event").and_then(Value::as_str) == Some("step_update")
            && val
                .pointer("/step_update/state")
                .and_then(Value::as_str)
                .is_none_or(|s| s == "DONE")
            && let Some(u) = val.pointer("/step_update/usage")
        {
            self.saw_agy_step_usage = true;
            let cache_read = u
                .get("cache_read_tokens")
                .and_then(Value::as_u64)
                .or_else(|| u.get("cached_tokens").and_then(Value::as_u64));
            if let Some(cr) = cache_read {
                let prev = self.cached_tokens.unwrap_or(0) as u64;
                self.cached_tokens = Some(prev.saturating_add(cr).min(u32::MAX as u64) as u32);
            }
            let raw_input = u.get("input_tokens").and_then(Value::as_u64);
            let step_input = if u.get("cache_read_tokens").is_some() {
                [raw_input, cache_read]
                    .into_iter()
                    .flatten()
                    .reduce(u64::saturating_add)
            } else {
                raw_input
            };
            if let Some(i) = step_input {
                let prev = self.input_tokens.unwrap_or(0) as u64;
                self.input_tokens = Some(prev.saturating_add(i).min(u32::MAX as u64) as u32);
            }
            if let Some(o) = u.get("output_tokens").and_then(Value::as_u64) {
                let prev = self.output_tokens.unwrap_or(0) as u64;
                self.output_tokens = Some(prev.saturating_add(o).min(u32::MAX as u64) as u32);
            }
            if let Some(t) = u.get("thinking_tokens").and_then(Value::as_u64)
                && t > 0
            {
                let prev = self.thinking_tokens.unwrap_or(0) as u64;
                self.thinking_tokens = Some(prev.saturating_add(t).min(u32::MAX as u64) as u32);
            }
            return;
        }
        if val.get("event").and_then(Value::as_str) == Some("result") && self.saw_agy_step_usage {
            return;
        }

        let Some(u) = val
            .pointer("/result/usage")
            .or_else(|| val.pointer("/step_update/usage"))
            .or_else(|| val.pointer("/message/usage"))
            .or_else(|| val.get("usage"))
            .or_else(|| val.get("stats"))
        else {
            return;
        };

        let cached = u
            .get("cached_tokens")
            .and_then(Value::as_u64)
            .or_else(|| u.get("cache_read_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("cache_read_input_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("cached_input_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("cachedContentTokenCount").and_then(Value::as_u64))
            .or_else(|| u.get("cached").and_then(Value::as_u64))
            .or_else(|| {
                u.pointer("/prompt_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
            })
            .or_else(|| {
                u.pointer("/input_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
            });
        if let Some(c) = cached {
            if c > 0 || self.cached_tokens.is_none() {
                self.cached_tokens = Some(c.min(u32::MAX as u64) as u32);
            }
        }

        let is_exclusive_cache_shape = u.get("cache_read_input_tokens").is_some()
            || u.get("cache_creation_input_tokens").is_some()
            || u.get("cache_read_tokens").is_some();
        let input = if is_exclusive_cache_shape {
            [
                "input_tokens",
                "cache_read_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ]
            .into_iter()
            .filter_map(|k| u.get(k).and_then(Value::as_u64))
            .reduce(u64::saturating_add)
        } else {
            u.get("input_tokens")
                .and_then(Value::as_u64)
                .or_else(|| u.get("prompt_tokens").and_then(Value::as_u64))
                .or_else(|| u.get("promptTokenCount").and_then(Value::as_u64))
        };
        if let Some(i) = input {
            self.input_tokens = Some(i.min(u32::MAX as u64) as u32);
        }

        if let Some(o) = u
            .get("output_tokens")
            .and_then(Value::as_u64)
            .or_else(|| u.get("completion_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("candidatesTokenCount").and_then(Value::as_u64))
        {
            self.output_tokens = Some(o.min(u32::MAX as u64) as u32);
        }

        let thinking = u
            .get("thinking_tokens")
            .and_then(Value::as_u64)
            .or_else(|| u.get("thoughts_token_count").and_then(Value::as_u64))
            .or_else(|| u.get("thoughtsTokenCount").and_then(Value::as_u64))
            .or_else(|| u.get("reasoning_tokens").and_then(Value::as_u64))
            .or_else(|| u.get("reasoning_output_tokens").and_then(Value::as_u64))
            .or_else(|| {
                u.pointer("/completion_tokens_details/reasoning_tokens")
                    .and_then(Value::as_u64)
            })
            .or_else(|| {
                u.pointer("/output_tokens_details/reasoning_tokens")
                    .and_then(Value::as_u64)
            })
            .or_else(|| {
                u.pointer("/output_tokens_details/thinking_tokens")
                    .and_then(Value::as_u64)
            });
        if let Some(t) = thinking {
            if t > 0 {
                self.thinking_tokens = Some(t.min(u32::MAX as u64) as u32);
            }
        }
    }
}
