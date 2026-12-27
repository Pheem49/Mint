//! Forwards a provider CLI's permission prompts to Mint's approval UI.
//!
//! The agent loop wraps each chat turn in [`forward_cli_permissions`]. The
//! bridge then runs `claude` with its stdio control protocol, turns every
//! `can_use_tool` request into an [`AgentApproval`], and writes the user's
//! answer back to the CLI. Without an approver the CLI keeps denying by itself.

use std::future::Future;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::{AgentApproval, ApprovalOutcome, MCP_ALLOW_ALL_SENTINEL};

pub(crate) type Approver<'a> =
    dyn FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send + 'a;

pub(super) struct PermissionRequest {
    approval: AgentApproval,
    reply: oneshot::Sender<Result<ApprovalOutcome, String>>,
}

pub(super) type PermissionSender = mpsc::UnboundedSender<PermissionRequest>;

tokio::task_local! {
    static PERMISSIONS: PermissionSender;
}

/// Runs `future`, answering any CLI permission request it raises with `approve`.
pub(crate) async fn forward_cli_permissions<F: Future>(
    approve: &mut Approver<'_>,
    future: F,
) -> F::Output {
    let (sender, mut requests) = mpsc::unbounded_channel::<PermissionRequest>();
    let future = PERMISSIONS.scope(sender, future);
    tokio::pin!(future);
    loop {
        tokio::select! {
            // Poll the turn first so tool cards reach the UI before their prompt.
            biased;
            output = &mut future => return output,
            Some(request) = requests.recv() => {
                let _ = request.reply.send(approve(&request.approval));
            }
        }
    }
}

pub(super) fn current_permission_sender() -> Option<PermissionSender> {
    PERMISSIONS.try_with(Clone::clone).ok()
}

/// The stdin line carrying the prompt in `--input-format stream-json` mode.
pub(super) fn claude_user_message(prompt: &str) -> String {
    let message = json!({
        "type": "user",
        "message": { "role": "user", "content": prompt },
    });
    format!("{message}\n")
}

/// Merges `extra` into the JSON after `--settings`; Claude reads only one.
pub(super) fn add_claude_settings(args: &mut Vec<String>, extra: Value) {
    let at = args.iter().position(|arg| arg == "--settings");
    let mut settings = at
        .and_then(|at| args.get(at + 1))
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if let (Some(settings), Value::Object(extra)) = (settings.as_object_mut(), extra) {
        settings.extend(extra);
    }
    match at {
        Some(at) if at + 1 < args.len() => args[at + 1] = settings.to_string(),
        _ => args.extend(["--settings".to_string(), settings.to_string()]),
    }
}

/// Answers one `control_request` line. Blocks until the user decides, so call
/// it from the subprocess reader thread only. Returns `None` for other events.
pub(super) fn answer_claude_control_request(
    event: &Value,
    sender: &PermissionSender,
    read_only: bool,
    turn_images: &[PathBuf],
) -> Option<String> {
    if event.get("type").and_then(Value::as_str) != Some("control_request") {
        return None;
    }
    let request_id = event.get("request_id")?.as_str()?;
    let request = event.get("request")?;
    let subtype = request.get("subtype").and_then(Value::as_str);
    if subtype != Some("can_use_tool") {
        let response = json!({
            "type": "control_response",
            "response": {
                "subtype": "error",
                "request_id": request_id,
                "error": "Unsupported control request",
            },
        });
        return Some(format!("{response}\n"));
    }

    let tool = request
        .get("tool_name")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let input = request.get("input").cloned().unwrap_or_else(|| json!({}));
    let decision = match decide(tool, &input, sender, read_only, turn_images) {
        Ok(()) => json!({ "behavior": "allow", "updatedInput": input }),
        Err(message) => json!({ "behavior": "deny", "message": message }),
    };
    let response = json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": decision,
        },
    });
    Some(format!("{response}\n"))
}

fn decide(
    tool: &str,
    input: &Value,
    sender: &PermissionSender,
    read_only: bool,
    turn_images: &[PathBuf],
) -> Result<(), String> {
    // Images attached to this turn are Mint's own temp files.
    if tool == "Read"
        && let Some(path) = input.get("file_path").and_then(Value::as_str)
        && turn_images.iter().any(|image| image == Path::new(path))
    {
        return Ok(());
    }
    if tool == "AskUserQuestion" {
        return Err("Ask the user with a Mint `ask_user` JSON action instead.".into());
    }
    if read_only {
        return Err("This turn is read-only (plan mode or a read-only agent).".into());
    }

    ask_user_permission(sender, approval_for(tool, input))
}

/// Shows `approval` to the user and blocks until it is answered. The error is
/// the reason to give the CLI for not running the action.
pub(super) fn ask_user_permission(
    sender: &PermissionSender,
    approval: AgentApproval,
) -> Result<(), String> {
    let (reply, answer) = oneshot::channel();
    sender
        .send(PermissionRequest { approval, reply })
        .map_err(|_| "The Mint turn ended before the user could answer.".to_string())?;
    match answer.blocking_recv() {
        Ok(Ok(ApprovalOutcome::Approved)) => Ok(()),
        Ok(Ok(ApprovalOutcome::Intercepted(answer))) if answer == MCP_ALLOW_ALL_SENTINEL => Ok(()),
        Ok(Ok(ApprovalOutcome::Intercepted(feedback))) => Err(format!(
            "The user did not approve this and said: {feedback}"
        )),
        Ok(Ok(ApprovalOutcome::Denied)) => Err("The user declined this action.".into()),
        Ok(Err(error)) => Err(format!("Mint could not ask for approval: {error}")),
        Err(_) => Err("The Mint turn ended before the user could answer.".into()),
    }
}

fn approval_for(tool: &str, input: &Value) -> AgentApproval {
    let text = |key: &str| {
        input
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match tool {
        "Bash" => AgentApproval::RunShell {
            command: text("command"),
            mode: "Claude CLI".into(),
            background: input
                .get("run_in_background")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        "Write" => AgentApproval::WriteFile {
            path: text("file_path"),
            diff: prefixed_lines('+', &text("content")),
            content: text("content"),
        },
        "Edit" => AgentApproval::WriteFile {
            path: text("file_path"),
            diff: format!(
                "{}{}{}",
                if input["replace_all"] == true {
                    "Replaces every occurrence:\n"
                } else {
                    ""
                },
                prefixed_lines('-', &text("old_string")),
                prefixed_lines('+', &text("new_string"))
            ),
            content: text("new_string"),
        },
        // Keeps Mint's MCP permission rules in force for Claude's MCP tools.
        _ if let Some((server, name)) = tool
            .strip_prefix("mcp__")
            .and_then(|rest| rest.split_once("__")) =>
        {
            AgentApproval::McpTool {
                server: server.to_string(),
                tool: name.to_string(),
                arguments: input.clone(),
            }
        }
        _ => AgentApproval::UserApproval {
            title: format!("Allow Claude CLI to use {tool}?"),
            prompt: serde_json::to_string_pretty(input).unwrap_or_else(|_| input.to_string()),
        },
    }
}

pub(super) fn prefixed_lines(prefix: char, text: &str) -> String {
    text.lines()
        .map(|line| format!("{prefix}{line}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn can_use_tool(tool: &str, input: Value) -> Value {
        json!({
            "type": "control_request",
            "request_id": "r1",
            "request": { "subtype": "can_use_tool", "tool_name": tool, "input": input },
        })
    }

    /// Runs one request against a user who always gives `outcome`.
    async fn answer(event: Value, read_only: bool, outcome: ApprovalOutcome) -> (Value, usize) {
        let mut asked = 0;
        let mut approve = |_: &AgentApproval| {
            asked += 1;
            Ok(outcome.clone())
        };
        let line = forward_cli_permissions(&mut approve, async {
            let sender = current_permission_sender().unwrap();
            tokio::task::spawn_blocking(move || {
                answer_claude_control_request(&event, &sender, read_only, &[])
            })
            .await
            .unwrap()
        })
        .await
        .unwrap();
        let value: Value = serde_json::from_str(&line).unwrap();
        (value["response"]["response"].clone(), asked)
    }

    #[tokio::test]
    async fn approved_request_allows_the_original_input() {
        let input = json!({ "command": "ls" });
        let (decision, asked) = answer(
            can_use_tool("Bash", input.clone()),
            false,
            ApprovalOutcome::Approved,
        )
        .await;
        assert_eq!(asked, 1);
        assert_eq!(decision["behavior"], "allow");
        assert_eq!(decision["updatedInput"], input);
    }

    #[tokio::test]
    async fn declined_request_is_denied() {
        let event = can_use_tool("Write", json!({ "file_path": "a", "content": "b" }));
        let (decision, asked) = answer(event, false, ApprovalOutcome::Denied).await;
        assert_eq!(asked, 1);
        assert_eq!(decision["behavior"], "deny");
    }

    #[tokio::test]
    async fn read_only_turn_denies_without_asking() {
        let event = can_use_tool("Bash", json!({ "command": "rm x" }));
        let (decision, asked) = answer(event, true, ApprovalOutcome::Approved).await;
        assert_eq!(asked, 0);
        assert_eq!(decision["behavior"], "deny");
    }

    #[test]
    fn edit_request_shows_old_and_new_lines() {
        let approval = approval_for(
            "Edit",
            &json!({ "file_path": "a.rs", "old_string": "old", "new_string": "new" }),
        );
        let AgentApproval::WriteFile { path, diff, .. } = approval else {
            panic!("expected a file approval");
        };
        assert_eq!(path, "a.rs");
        assert_eq!(diff, "-old\n+new\n");
    }
}
