//! Mobile-first remote coding session support for Telegram, LINE, and Slack.
//!
//! Provides interactive remote approvals (sync bridge into `orchestrate_agent_loop`),
//! compact mobile diff summaries, `/undo` & `/status` commands backed by git
//! checkpoints, and live bridge connection verification.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::oneshot;

use crate::{
    AgentApproval, AgentProgress, ApprovalOutcome, MintConfig, list_checkpoints,
    rollback_checkpoint,
};

const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteDecision {
    Approve,
    Always,
    Reject,
}

impl RemoteDecision {
    pub fn into_outcome(self) -> ApprovalOutcome {
        match self {
            Self::Approve | Self::Always => ApprovalOutcome::Approved,
            Self::Reject => ApprovalOutcome::Denied,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Approve => "✅ Approved",
            Self::Always => "✅ Approved (session)",
            Self::Reject => "❌ Rejected",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteAction {
    Approval(String, RemoteDecision),
    Undo,
}

fn pending_approvals() -> &'static Mutex<HashMap<String, oneshot::Sender<RemoteDecision>>> {
    static PENDING: OnceLock<Mutex<HashMap<String, oneshot::Sender<RemoteDecision>>>> =
        OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn has_pending_approval(session_key: &str) -> bool {
    pending_approvals()
        .lock()
        .map(|map| map.contains_key(session_key))
        .unwrap_or(false)
}

pub fn register_pending_approval(session_key: &str) -> oneshot::Receiver<RemoteDecision> {
    let (tx, rx) = oneshot::channel();
    if let Ok(mut map) = pending_approvals().lock() {
        map.insert(session_key.to_owned(), tx);
    }
    rx
}

pub fn resolve_pending_approval(session_key: &str, decision: RemoteDecision) -> bool {
    let sender = pending_approvals()
        .lock()
        .ok()
        .and_then(|mut map| map.remove(session_key));
    match sender {
        Some(tx) => tx.send(decision).is_ok(),
        None => false,
    }
}

pub fn clear_pending_approval(session_key: &str) {
    if let Ok(mut map) = pending_approvals().lock() {
        map.remove(session_key);
    }
}

pub fn parse_text_approval(text: &str) -> Option<RemoteDecision> {
    match text.trim().to_ascii_lowercase().as_str() {
        "yes" | "y" | "approve" | "ok" | "1" => Some(RemoteDecision::Approve),
        "always" | "all" | "2" => Some(RemoteDecision::Always),
        "no" | "n" | "reject" | "cancel" | "deny" | "0" => Some(RemoteDecision::Reject),
        _ => None,
    }
}

pub fn try_resolve_text_approval(session_key: &str, text: &str) -> bool {
    if !has_pending_approval(session_key) {
        return false;
    }
    if let Some(decision) = parse_text_approval(text) {
        return resolve_pending_approval(session_key, decision);
    }
    false
}

pub fn parse_callback_action(data: &str) -> Option<RemoteAction> {
    let trimmed = data.trim();
    if trimmed == "undo" {
        return Some(RemoteAction::Undo);
    }
    let (action, key) = trimmed.split_once(':')?;
    let decision = match action {
        "approve" => RemoteDecision::Approve,
        "always" => RemoteDecision::Always,
        "reject" => RemoteDecision::Reject,
        _ => return None,
    };
    if key.is_empty() {
        return None;
    }
    Some(RemoteAction::Approval(key.to_owned(), decision))
}

pub fn bridge_requires_approval(config: &MintConfig) -> bool {
    config
        .extra
        .get("bridgeRequireApproval")
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

pub fn format_approval_prompt(approval: &AgentApproval) -> String {
    let mut lines = match approval {
        AgentApproval::WriteFile { path, diff, .. }
        | AgentApproval::ApplyPatch { path, diff, .. } => {
            let mut out = vec![format!("🔐 Mint wants to edit `{path}`")];
            let preview: String = diff.lines().take(8).collect::<Vec<_>>().join("\n");
            if !preview.trim().is_empty() {
                let clipped: String = preview.chars().take(360).collect();
                out.push(format!("```diff\n{clipped}\n```"));
            }
            out
        }
        AgentApproval::RunShell { command, .. } => {
            let cmd: String = command.chars().take(240).collect();
            vec![format!("🔐 Mint wants to run:\n`{cmd}`")]
        }
        AgentApproval::McpTool { server, tool, .. } => {
            vec![format!("🔐 Mint wants to call MCP `{server}/{tool}`")]
        }
        AgentApproval::UserApproval { title, prompt } => {
            vec![format!(
                "🔐 {title}\n{}",
                prompt.chars().take(240).collect::<String>()
            )]
        }
        AgentApproval::AskUser { question, .. } => {
            vec![format!("❓ {question}")]
        }
        AgentApproval::RunPlugin { name, instruction } => {
            vec![format!(
                "🔐 Mint wants to run plugin `{name}`: {}",
                instruction.chars().take(200).collect::<String>()
            )]
        }
        AgentApproval::NoteWrite { path, .. } => {
            vec![format!("🔐 Mint wants to write note `{path}`")]
        }
        AgentApproval::ExitPlanMode { .. } => {
            vec!["🔐 Mint is ready to exit Plan Mode and execute.".to_owned()]
        }
        AgentApproval::EnterPlanMode { reason } => {
            vec![format!("🔐 Mint wants to enter Plan Mode: {reason}")]
        }
        _ => vec!["🔐 Mint needs your approval to continue.".to_owned()],
    };
    lines.push("Tap a button below or reply: yes / always / no (5m timeout)".to_owned());
    lines.join("\n")
}

/// Blocks the current agent-loop worker thread (via `block_in_place`) until the
/// remote user approves/rejects or the 5-minute timeout expires.
pub fn wait_for_remote_approval<F>(
    session_key: &str,
    approval: &AgentApproval,
    mut send_prompt: F,
) -> Result<RemoteDecision, String>
where
    F: FnMut(String),
{
    let rx = register_pending_approval(session_key);
    send_prompt(format_approval_prompt(approval));
    let decision = tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(async {
            match tokio::time::timeout(APPROVAL_TIMEOUT, rx).await {
                Ok(Ok(choice)) => Some(choice),
                _ => None,
            }
        })
    });
    clear_pending_approval(session_key);
    match decision {
        Some(choice) => Ok(choice),
        None => {
            send_prompt("⏱️ Approval timed out after 5 minutes — action rejected.".to_owned());
            Ok(RemoteDecision::Reject)
        }
    }
}

pub fn record_tool_change(progress: &AgentProgress, modified_files: &mut Vec<String>) {
    if let AgentProgress::ToolEnd {
        action,
        input,
        status,
        ..
    } = progress
        && matches!(
            status,
            None | Some(crate::integrations::mcp_result::ToolStatus::Success)
        )
        && matches!(
            action.as_str(),
            "write_file" | "edit_file" | "apply_patch" | "delete_file" | "create_file"
        )
        && let Some(path) = input.get("path").and_then(|v| v.as_str())
    {
        let label = path.trim();
        if !label.is_empty() && !modified_files.iter().any(|existing| existing == label) {
            modified_files.push(label.to_owned());
        }
    }
}

pub fn format_mobile_result(summary: &str, modified_files: &[String]) -> String {
    let base = summary.trim();
    if modified_files.is_empty() {
        return base.to_owned();
    }
    let mut seen = HashSet::new();
    let files: Vec<&str> = modified_files
        .iter()
        .map(String::as_str)
        .filter(|item| seen.insert(*item))
        .take(8)
        .collect();
    let suffix = format!("\n\n📁 Changes:\n• {}", files.join("\n• "));
    let combined = format!("{base}{suffix}");
    if combined.chars().count() <= 3500 {
        combined
    } else {
        let truncated: String = combined.chars().take(3480).collect();
        format!("{truncated}…")
    }
}

pub fn handle_remote_command(
    text: &str,
    chat_id: &str,
    workspace: Option<&Path>,
    config: &MintConfig,
    session_key: Option<&str>,
) -> Option<String> {
    let cmd = text.split_whitespace().next()?.to_ascii_lowercase();
    match cmd.as_str() {
        "/undo" => {
            let Some(root) = workspace.filter(|p| p.exists()) else {
                return Some("No active workspace found to undo.".to_owned());
            };
            let checkpoints = list_checkpoints(chat_id);
            let Some(latest) = checkpoints.last() else {
                return Some("No checkpoint available to undo in this session.".to_owned());
            };
            match rollback_checkpoint(root, latest) {
                Ok(msg) => Some(format!("↩️ Undone: {msg}")),
                Err(err) => Some(format!("Undo failed: {err}")),
            }
        }
        "/status" => {
            let ws = workspace
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "(none)".to_owned());
            let require_approval = bridge_requires_approval(config);
            let pending = session_key.is_some_and(has_pending_approval);
            Some(format!(
                "Mint Remote Status\n• Provider: {} ({})\n• Workspace: {}\n• Mobile Approval: {}\n• Pending Approval: {}",
                config.ai_provider,
                config.active_model(),
                ws,
                if require_approval { "Required" } else { "Auto" },
                if pending { "Yes (waiting)" } else { "No" }
            ))
        }
        _ => None,
    }
}

pub async fn test_bridge_connection(channel: &str, config: &MintConfig) -> Result<String, String> {
    let client = crate::HTTP_CLIENT.clone();
    let setting = |key: &str| {
        config
            .extra
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("")
            .to_owned()
    };

    match channel.trim().to_ascii_lowercase().as_str() {
        "telegram" => {
            let token = setting("telegramBotToken");
            if token.is_empty() {
                return Err("Missing Telegram Bot Token".to_owned());
            }
            let res: serde_json::Value = client
                .get(format!("https://api.telegram.org/bot{token}/getMe"))
                .send()
                .await
                .map_err(|e| e.to_string())?
                .json()
                .await
                .map_err(|e| e.to_string())?;
            if res["ok"].as_bool() == Some(true) {
                let username = res["result"]["username"].as_str().unwrap_or("bot");
                Ok(format!("Connected to @{username}"))
            } else {
                Err(res["description"]
                    .as_str()
                    .unwrap_or("Invalid Telegram Bot Token")
                    .to_owned())
            }
        }
        "slack" => {
            let bot_token = setting("slackBotToken");
            if bot_token.is_empty() {
                return Err("Missing Slack Bot Token (xoxb-...)".to_owned());
            }
            let res: serde_json::Value = client
                .post("https://slack.com/api/auth.test")
                .bearer_auth(&bot_token)
                .send()
                .await
                .map_err(|e| e.to_string())?
                .json()
                .await
                .map_err(|e| e.to_string())?;
            if res["ok"].as_bool() == Some(true) {
                let team = res["team"].as_str().unwrap_or("Slack");
                let user = res["user"].as_str().unwrap_or("bot");
                Ok(format!("Connected to {team} as @{user}"))
            } else {
                Err(res["error"]
                    .as_str()
                    .unwrap_or("Slack auth.test failed")
                    .to_owned())
            }
        }
        "line" => {
            let token = setting("lineChannelAccessToken");
            if token.is_empty() {
                return Err("Missing LINE Channel Access Token".to_owned());
            }
            let resp = client
                .get("https://api.line.me/v2/bot/info")
                .bearer_auth(&token)
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if !resp.status().is_success() {
                return Err(format!("LINE API returned HTTP {}", resp.status()));
            }
            let res: serde_json::Value = resp.json().await.map_err(|e| e.to_string())?;
            let name = res["displayName"].as_str().unwrap_or("LINE Bot");
            Ok(format!("Connected to {name}"))
        }
        other => Err(format!("Unsupported bridge test channel: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_text_approvals() {
        assert_eq!(parse_text_approval("yes"), Some(RemoteDecision::Approve));
        assert_eq!(parse_text_approval("ALWAYS"), Some(RemoteDecision::Always));
        assert_eq!(parse_text_approval("no"), Some(RemoteDecision::Reject));
        assert_eq!(parse_text_approval("fix the bug"), None);
    }

    #[test]
    fn parses_callback_actions() {
        assert_eq!(
            parse_callback_action("approve:telegram:123"),
            Some(RemoteAction::Approval(
                "telegram:123".to_owned(),
                RemoteDecision::Approve
            ))
        );
        assert_eq!(
            parse_callback_action("always:slack:U1"),
            Some(RemoteAction::Approval(
                "slack:U1".to_owned(),
                RemoteDecision::Always
            ))
        );
        assert_eq!(
            parse_callback_action("reject:line:U2"),
            Some(RemoteAction::Approval(
                "line:U2".to_owned(),
                RemoteDecision::Reject
            ))
        );
        assert_eq!(parse_callback_action("undo"), Some(RemoteAction::Undo));
        assert_eq!(parse_callback_action("unknown:1"), None);
    }

    #[test]
    fn resolves_pending_approval_once() {
        let key = "test:approval:1";
        let mut rx = register_pending_approval(key);
        assert!(has_pending_approval(key));
        assert!(resolve_pending_approval(key, RemoteDecision::Approve));
        assert!(!has_pending_approval(key));
        assert_eq!(rx.try_recv(), Ok(RemoteDecision::Approve));
    }

    #[test]
    fn formats_mobile_result_with_changes() {
        let out =
            format_mobile_result("Fixed login.", &["src/auth.rs".into(), "src/lib.rs".into()]);
        assert!(out.contains("Fixed login."));
        assert!(out.contains("📁 Changes:"));
        assert!(out.contains("• src/auth.rs"));
        assert!(out.contains("• src/lib.rs"));
    }
}
