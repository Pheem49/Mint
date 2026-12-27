//! One Codex turn over `codex app-server` (JSON-RPC on stdio).
//!
//! `codex exec` rejects every approval request, so turns that can ask the user
//! run here instead. Server messages are translated into `codex exec --json`
//! events, which keeps one parser for tool cards, text, usage and compaction.

use std::collections::HashMap;
use std::io::Write;

use serde_json::{Value, json};

use super::permission::{PermissionSender, ask_user_permission, prefixed_lines};
use crate::AgentApproval;

const INITIALIZE_ID: u64 = 1;
const THREAD_ID: u64 = 2;
const TURN_ID: u64 = 3;

pub(super) struct CodexTurnSettings {
    pub model: String,
    pub effort: Option<String>,
    pub workspace: Option<String>,
    pub resume_thread_id: Option<String>,
    pub prompt: String,
    pub read_only: bool,
}

#[derive(Default, Clone, Copy)]
struct Usage {
    input: u64,
    cached: u64,
    output: u64,
    reasoning: u64,
}

pub(super) struct CodexTurn<W: Write> {
    stdin: W,
    permissions: PermissionSender,
    settings: CodexTurnSettings,
    thread_id: Option<String>,
    /// File changes by item id: the approval request only names the item.
    file_changes: HashMap<String, Vec<Value>>,
    usage: Option<Usage>,
    /// The turn reached `turn/completed`; the server can be stopped.
    pub done: bool,
    /// Set when the server could not start a turn at all.
    pub handshake_error: Option<String>,
}

impl<W: Write> CodexTurn<W> {
    pub(super) fn start(
        stdin: W,
        permissions: PermissionSender,
        settings: CodexTurnSettings,
    ) -> Self {
        let mut turn = Self {
            stdin,
            permissions,
            settings,
            thread_id: None,
            file_changes: HashMap::new(),
            usage: None,
            done: false,
            handshake_error: None,
        };
        turn.send(json!({
            "id": INITIALIZE_ID,
            "method": "initialize",
            "params": { "clientInfo": { "name": "mint", "version": env!("CARGO_PKG_VERSION") } },
        }));
        turn
    }

    fn send(&mut self, message: Value) {
        // A closed pipe surfaces as EOF on stdout, so errors are not needed here.
        let _ = writeln!(self.stdin, "{message}");
        let _ = self.stdin.flush();
    }

    pub(super) fn started(&self) -> bool {
        self.thread_id.is_some()
    }

    pub(super) fn resuming(&self) -> bool {
        self.settings.resume_thread_id.is_some() && self.thread_id.is_none()
    }

    /// Handles one server line and returns the `codex exec` events it stands for.
    pub(super) fn handle(&mut self, line: &str) -> Vec<String> {
        let Ok(message) = serde_json::from_str::<Value>(line.trim()) else {
            return Vec::new();
        };
        let id = message.get("id").cloned();
        let events = match message.get("method").and_then(Value::as_str) {
            Some(method) => {
                let params = message.get("params").cloned().unwrap_or_default();
                match id {
                    Some(id) => {
                        self.answer_request(id, method, &params);
                        Vec::new()
                    }
                    None => self.notification(method, &params),
                }
            }
            None => self.response(id.and_then(|id| id.as_u64()), &message),
        };
        events.iter().map(Value::to_string).collect()
    }

    fn response(&mut self, id: Option<u64>, message: &Value) -> Vec<Value> {
        if let Some(error) = message.get("error") {
            self.handshake_error = Some(
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Codex app-server rejected the request")
                    .to_string(),
            );
            return Vec::new();
        }
        match id {
            Some(INITIALIZE_ID) => {
                self.send(json!({ "method": "initialized" }));
                // A read-only sandbox makes every write come back as a request.
                let mut params = json!({
                    "approvalPolicy": "on-request",
                    "approvalsReviewer": "user",
                    "sandbox": "read-only",
                });
                if let Some(workspace) = &self.settings.workspace {
                    params["cwd"] = json!(workspace);
                }
                if !self.settings.model.trim().is_empty() {
                    params["model"] = json!(self.settings.model);
                }
                let method = match &self.settings.resume_thread_id {
                    Some(thread_id) => {
                        params["threadId"] = json!(thread_id);
                        "thread/resume"
                    }
                    None => "thread/start",
                };
                self.send(json!({ "id": THREAD_ID, "method": method, "params": params }));
                Vec::new()
            }
            Some(THREAD_ID) => {
                let Some(thread_id) = message
                    .pointer("/result/thread/id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                else {
                    self.handshake_error = Some("Codex app-server returned no thread id".into());
                    return Vec::new();
                };
                self.thread_id = Some(thread_id.clone());
                let mut params = json!({
                    "threadId": thread_id,
                    "input": [{ "type": "text", "text": self.settings.prompt }],
                });
                if let Some(effort) = &self.settings.effort {
                    params["effort"] = json!(effort);
                    params["summary"] = json!("detailed");
                }
                self.send(json!({ "id": TURN_ID, "method": "turn/start", "params": params }));
                vec![json!({ "type": "thread.started", "thread_id": thread_id })]
            }
            _ => Vec::new(),
        }
    }

    fn notification(&mut self, method: &str, params: &Value) -> Vec<Value> {
        // Native subagents report on their own threads.
        if let Some(thread) = params.get("threadId").and_then(Value::as_str)
            && self.thread_id.as_deref().is_some_and(|own| own != thread)
        {
            return Vec::new();
        }
        match method {
            "item/started" => self.item("item.started", &params["item"]),
            "item/completed" => self.item("item.completed", &params["item"]),
            "thread/tokenUsage/updated" => {
                // `last` is one model request; a turn can make several.
                let last = &params["tokenUsage"]["last"];
                let count = |key: &str| last.get(key).and_then(Value::as_u64).unwrap_or(0);
                let usage = self.usage.get_or_insert_default();
                usage.input += count("inputTokens");
                usage.cached += count("cachedInputTokens");
                usage.output += count("outputTokens");
                usage.reasoning += count("reasoningOutputTokens");
                Vec::new()
            }
            "turn/completed" => {
                self.done = true;
                let turn = &params["turn"];
                if turn["status"] == "failed" {
                    return vec![json!({ "type": "turn.failed", "error": turn["error"] })];
                }
                let usage = self.usage.unwrap_or_default();
                vec![json!({
                    "type": "turn.completed",
                    "usage": {
                        "input_tokens": usage.input,
                        "cached_input_tokens": usage.cached,
                        "output_tokens": usage.output,
                        "reasoning_output_tokens": usage.reasoning,
                    },
                })]
            }
            _ => Vec::new(),
        }
    }

    fn item(&mut self, event: &str, item: &Value) -> Vec<Value> {
        let id = item["id"].as_str().unwrap_or("codex-item").to_string();
        let completed = event == "item.completed";
        let ok = item["status"] == "completed";
        let translated = match item["type"].as_str() {
            Some("agentMessage") if completed => {
                json!({ "type": "agent_message", "id": id, "text": item["text"] })
            }
            Some("reasoning") if completed => {
                json!({ "type": "reasoning", "id": id, "summary": item["summary"] })
            }
            Some("commandExecution") => {
                let mut command = json!({
                    "type": "command_execution",
                    "id": id,
                    "command": item["command"],
                    "aggregated_output": item["aggregatedOutput"],
                });
                if completed {
                    // A declined command has no exit code and must not look successful.
                    command["exit_code"] =
                        json!(item["exitCode"].as_i64().unwrap_or(if ok { 0 } else { 1 }));
                }
                command
            }
            Some("fileChange") => {
                let changes = item["changes"].as_array().cloned().unwrap_or_default();
                self.file_changes.insert(id.clone(), changes.clone());
                if !(completed && ok) {
                    return Vec::new();
                }
                let changes: Vec<Value> = changes
                    .iter()
                    .map(|c| json!({ "path": c["path"], "kind": c["kind"]["type"] }))
                    .collect();
                json!({ "type": "file_change", "id": id, "changes": changes })
            }
            Some("contextCompaction") => json!({ "type": "context_compaction", "id": id }),
            Some("mcpToolCall") => json!({
                "type": "mcp_tool_call",
                "id": id,
                "tool": item["tool"],
                "arguments": item["arguments"],
                "result": item["result"],
            }),
            _ => return Vec::new(),
        };
        vec![json!({ "type": event, "item": translated })]
    }

    fn answer_request(&mut self, id: Value, method: &str, params: &Value) {
        let result = match method {
            "item/commandExecution/requestApproval" => {
                let allowed =
                    self.allowed(command_approval(params, self.settings.workspace.as_deref()));
                json!({ "decision": if allowed { "accept" } else { "decline" } })
            }
            "item/fileChange/requestApproval" => {
                let approval = self.file_approval(params);
                let allowed = self.allowed(approval);
                json!({ "decision": if allowed { "accept" } else { "decline" } })
            }
            "item/permissions/requestApproval" => {
                let allowed = self.allowed(AgentApproval::UserApproval {
                    title: "Allow Codex CLI extra permissions?".into(),
                    prompt: format!(
                        "{}\n{}",
                        params["reason"].as_str().unwrap_or_default(),
                        params["permissions"]
                    ),
                });
                let granted = if allowed {
                    params["permissions"].clone()
                } else {
                    json!({})
                };
                json!({ "permissions": granted, "scope": "turn" })
            }
            "mcpServer/elicitation/request" => json!({ "action": "decline" }),
            _ => {
                self.send(json!({
                    "id": id,
                    "error": { "code": -32601, "message": "Unsupported by Mint" },
                }));
                return;
            }
        };
        self.send(json!({ "id": id, "result": result }));
    }

    fn allowed(&self, approval: AgentApproval) -> bool {
        // Plan mode and read-only agents never prompt.
        !self.settings.read_only && ask_user_permission(&self.permissions, approval).is_ok()
    }

    fn file_approval(&self, params: &Value) -> AgentApproval {
        let changes = params["itemId"]
            .as_str()
            .and_then(|id| self.file_changes.get(id))
            .map(Vec::as_slice)
            .unwrap_or_default();
        let paths: Vec<&str> = changes.iter().filter_map(|c| c["path"].as_str()).collect();
        let moved = changes.iter().any(|c| c["kind"]["move_path"].is_string());
        let diff: String = changes
            .iter()
            .map(|change| {
                let path = change["path"].as_str().unwrap_or_default();
                let body = change["diff"].as_str().unwrap_or_default();
                // Updates arrive as unified diffs; added and deleted files as
                // their bare content.
                let body = match change["kind"]["type"].as_str() {
                    Some("add") => prefixed_lines('+', body),
                    Some("delete") => prefixed_lines('-', body),
                    _ => format!("{}\n", body.trim_end()),
                };
                match change["kind"]["move_path"].as_str() {
                    Some(target) => format!("{path} -> {target}\n{body}"),
                    None if paths.len() > 1 => format!("{path}\n{body}"),
                    None => body,
                }
            })
            .collect();
        // A saved "always allow" rule matches one path. Anything wider than one
        // file gets a prompt that rules cannot answer.
        let grant_root = params["grantRoot"].as_str();
        // Deleting is never an ordinary edit.
        let deletes = changes.iter().any(|c| c["kind"]["type"] == "delete");
        if paths.len() != 1 || moved || deletes || grant_root.is_some() {
            let scope = grant_root
                .map(|root| format!("Also grants writes under: {root}\n"))
                .unwrap_or_default();
            return AgentApproval::UserApproval {
                title: "Allow Codex CLI to change files?".into(),
                prompt: format!("{scope}{diff}"),
            };
        }
        AgentApproval::WriteFile {
            path: paths[0].to_string(),
            content: diff.clone(),
            diff,
        }
    }
}

fn command_approval(params: &Value, workspace: Option<&str>) -> AgentApproval {
    // Relative paths are judged from the workspace, so it has to run there.
    let inside = match (params["cwd"].as_str(), workspace) {
        (Some(cwd), Some(root)) => std::path::Path::new(cwd).starts_with(root),
        _ => true,
    };
    let plain = inside
        && params["networkApprovalContext"].is_null()
        && matches!(params["kind"].as_str(), None | Some("command"));
    match params["command"].as_str() {
        Some(command) if plain => AgentApproval::RunShell {
            command: command.to_string(),
            mode: "Codex CLI".into(),
            background: false,
        },
        // Network access and terminal input are more than the command text.
        _ => AgentApproval::UserApproval {
            title: "Allow this Codex CLI action?".into(),
            prompt: serde_json::to_string_pretty(params).unwrap_or_else(|_| params.to_string()),
        },
    }
}
