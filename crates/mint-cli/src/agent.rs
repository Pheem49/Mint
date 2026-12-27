use std::io::{self, Write};
use std::path::Path;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

use ansi_to_tui::IntoText;
use anyhow::{Result, anyhow};
use mint_core::{
    AgentApproval, AgentProgress, AgentResult, ApprovalOutcome, AskUserOption, CHAT_CLI_ID,
    ExecutionState, MemoryStore, MintConfig, OrchestrationError, PermissionDecision,
    PermissionRule, orchestrate_agent_loop, permission_decision_for,
};
use syntect::easy::HighlightLines;
use syntect::highlighting::ThemeSet;
use syntect::parsing::SyntaxSet;
use syntect::util::as_24_bit_terminal_escaped;

use crate::markdown;

mod approval_prompts;
pub(crate) mod diff_render;
mod live_status;
mod markdown_render;
use approval_prompts::*;
pub(crate) use diff_render::*;
pub(crate) use live_status::*;
pub(crate) use markdown_render::*;

const RESET: &str = crate::terminal_theme::ANSI_RESET;
const MINT: &str = crate::terminal_theme::ANSI_ACCENT;
const GREEN: &str = crate::terminal_theme::ANSI_ACCENT;
const RED: &str = crate::terminal_theme::ANSI_ERROR;
const YELLOW: &str = crate::terminal_theme::ANSI_WARNING;
const BLUE: &str = crate::terminal_theme::ANSI_BLUE;
const CYAN: &str = crate::terminal_theme::ANSI_BLUE;
const DIM: &str = crate::terminal_theme::ANSI_MUTED;
const BRIGHT: &str = crate::terminal_theme::ANSI_BRIGHT_TEXT;
const WHITE: &str = crate::terminal_theme::ANSI_TEXT;
const BOLD: &str = crate::terminal_theme::ANSI_BOLD;
const BG_ADD: &str = crate::terminal_theme::ANSI_ADD;
const BG_DEL: &str = crate::terminal_theme::ANSI_DELETE;

#[derive(Debug, Clone, Default)]
pub struct AgentOptions {
    pub fast_mode: bool,
    pub plan_mode: bool,
    /// Keeps a lightweight, typeable input box pinned under the live status
    /// region for the duration of this turn. Enter queues the typed text
    /// (into the `Arc<Mutex<Vec<String>>>` passed to
    /// `run_code_agent_with_options`) rather than sending it immediately —
    /// the caller drains that queue once this turn returns and dispatches
    /// each entry as its own follow-up turn. Only meaningful on an
    /// interactive TTY; one-shot/non-interactive callers should leave this
    /// `false`.
    pub queueing: bool,
    /// Restricts this turn's `mcp_tool`/`mcp_list_tools` calls to this one
    /// configured MCP server — set by an `@servername` mention in the typed
    /// query, mirroring the GUI composer's `@` mention picker.
    pub pinned_mcp_server: Option<String>,
    /// Chat ID / session ID for this turn. Defaults to `CHAT_CLI_ID` if omitted.
    pub chat_id: Option<String>,
    pub image_name: Option<String>,
    /// Full-screen UI event sink. When present, agent output never writes
    /// directly to stdout and stdin remains owned by the TUI controller.
    pub tui: Option<crate::interactive::TuiHandle>,
}

pub async fn run_code_agent(task: &str, root: &Path, config: &MintConfig) -> Result<AgentResult> {
    run_code_agent_with_image(task, root, config, None, None).await
}

pub async fn run_code_agent_with_image(
    task: &str,
    root: &Path,
    config: &MintConfig,
    image_data_uri: Option<String>,
    video_data_uri: Option<String>,
) -> Result<AgentResult> {
    run_code_agent_with_options(
        task,
        root,
        config,
        image_data_uri,
        video_data_uri,
        AgentOptions::default(),
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(Mutex::new(None)),
    )
    .await
}

/// Human-readable `(is_activity, label)` for a `ToolStart` whose action
/// didn't already get a more specific rendering (`explored_action_label`'s
/// grouped file/search targets, the plan/skill/memory special cases). Shared
fn get_field_alias<'a>(input: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    for &k in keys {
        if let Some(v) = input.get(k).and_then(|v| v.as_str()) {
            let trimmed = v.trim();
            if !trimmed.is_empty() && !mint_core::is_dummy_value(trimmed) {
                return Some(trimmed);
            }
        }
    }
    None
}

/// Helper to format a readable label for a tool action. Used symmetrically
/// between the top-level progress handler and the nested-subagent one so a
/// subagent's own tool calls get the same descriptive labels the top-level
/// agent's do, not just a bare `[action] Using tool...` fallback.
fn generic_tool_label(action: &str, input: &serde_json::Value) -> (bool, String) {
    match action {
        "web_search" => {
            let query = get_field_alias(
                input,
                &[
                    "query",
                    "q",
                    "keyword",
                    "search",
                    "prompt",
                    "searchTerm",
                    "search_term",
                ],
            )
            .unwrap_or("");
            (
                true,
                format!("[web_search] Searching the web for \"{}\"...", query),
            )
        }
        "run_shell" => {
            let command = get_field_alias(
                input,
                &["command", "cmd", "script", "exec", "code", "bash", "sh"],
            )
            .unwrap_or("");
            let background = input
                .get("background")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            (
                false,
                if background {
                    format!("[run_shell] Starting background command: `{}`...", command)
                } else {
                    format!("[run_shell] Running command: `{}`...", command)
                },
            )
        }
        "shell_output" => {
            let job_id = input.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
            (
                false,
                format!("[shell_output] Checking background job {}...", job_id),
            )
        }
        "read_terminal" => (false, "[read_terminal] Reading the terminal...".into()),
        "kill_shell" => {
            let job_id = input.get("job_id").and_then(|v| v.as_str()).unwrap_or("");
            (
                false,
                format!("[kill_shell] Stopping background job {}...", job_id),
            )
        }
        "git_status" | "git_diff" | "git_log" | "git_branch" => {
            (false, format!("[{}] Reading repository state...", action))
        }
        "create_plan" | "update_plan" => (false, format!("[{}] Updating task plan...", action)),
        "request_user_approval" => (
            false,
            "[request_user_approval] Waiting for approval...".into(),
        ),
        "ask_user" => (false, "[ask_user] Waiting for user answer...".into()),
        "detect_project" => (false, "[detect_project] Detecting project type...".into()),
        "list_tests" => (false, "[list_tests] Listing tests...".into()),
        "read_diagnostics" => (false, "[read_diagnostics] Reading diagnostics...".into()),
        "view_image" => {
            let path = input.get("path").and_then(|v| v.as_str()).unwrap_or("");
            (false, format!("[view_image] Reading image: {}...", path))
        }
        "write_file" => {
            let path = input.get("path").and_then(|v| v.as_str()).unwrap_or("");
            (false, format!("[write_file] Writing file: {}...", path))
        }
        "note_write" => {
            let name = input.get("name").and_then(|v| v.as_str()).unwrap_or("");
            (false, format!("[note_write] Writing note: {}...", name))
        }
        "apply_patch" => {
            let path = input
                .get("patch")
                .and_then(|p| p.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            (false, format!("[apply_patch] Patching file: {}...", path))
        }
        "dispatch_agents" => {
            let tasks_len = input
                .get("tasks")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(1);
            (
                false,
                format!("├── [{CYAN}swarm{RESET}] Dispatching {tasks_len} sub-agent(s)..."),
            )
        }
        "dispatch_subagent" => {
            let name = input
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("subagent");
            let instruction = input
                .get("instruction")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let summary = if instruction.len() > 60 {
                let mut end = 57;
                while !instruction.is_char_boundary(end) {
                    end -= 1;
                }
                format!("{}...", &instruction[..end])
            } else {
                instruction.to_string()
            };
            (
                false,
                if summary.is_empty() {
                    format!("├── [{CYAN}{name}{RESET}] Subagent dispatched")
                } else {
                    format!("├── [{CYAN}{name}{RESET}] Subagent dispatched: {DIM}{summary}{RESET}")
                },
            )
        }
        "mcp_tool" => {
            let tool_name = input.get("tool").and_then(|v| v.as_str()).unwrap_or("");
            (
                false,
                format!("[mcp_tool] Running MCP tool: {}...", tool_name),
            )
        }
        _ => (false, format!("[{}] Using tool...", action)),
    }
}

/// Renders a live-status context-window suffix like `" • Context: 42%"`, or
/// empty once the fresh-task/low-single-digit case isn't worth the noise.
/// Shared by the per-step `AgentProgress::Thinking` handler and the 150ms
/// ticker below it, which both rebuild the same `thinking` label text.
fn context_pct_suffix(context_pct: Option<u8>) -> String {
    context_pct
        .filter(|&p| p >= 5)
        .map(|p| format!(" • Context: {p}%"))
        .unwrap_or_default()
}

/// Live-status token-count suffix, honest about whether it's real progress
/// or a pre-first-response guess. Once step 1 has reported real counts:
/// `" • ↑ 7.4k · ↓ 50"` — `↑` is the latest step's context (prompt) size,
/// `↓` is the running generated total, counting up during the turn the way
/// Claude Code's own status line does (see `projected_generated_tokens`).
/// Before that: `" • ↑ ~2.1k"`, the request-size estimate (an estimate of
/// the *input*), so a single-step turn still shows *some* number while
/// waiting instead of nothing. Empty when neither is available. No ANSI
/// styling here — this string is embedded in the wave-animated "Thinking…"
/// label, whose `{BRIGHT}…{RESET}` metadata wrapper would fight an inline
/// dim code; the `↑` dim treatment lives only in the final turn footer
/// (`res.*` path below). Shared by the per-step `AgentProgress::Thinking`
/// handler and the 150ms ticker, same reasoning as `context_pct_suffix`.
fn live_tokens_suffix(status: &LiveStatus) -> String {
    if status.tokens_used == 0 {
        return if status.estimated_tokens == 0 {
            String::new()
        } else {
            format!(
                " • ↑ ~{}",
                format_token_count_bare(projected_estimated_tokens(status))
            )
        };
    }
    format!(
        " • ↑ {} · ↓ {}",
        format_token_count_bare(status.input_tokens),
        format_token_count_bare(projected_generated_tokens(status))
    )
}

/// Live-status label shown while every configured provider is unreachable —
/// built once here so both the per-attempt `AgentProgress::WaitingForNetwork`
/// handler and the 150ms ticker (which must keep re-rendering it between
/// attempts, not just at the moment each one starts) stay in sync.
fn waiting_for_network_label(attempt: usize, max_attempts: usize) -> String {
    format!("No internet connection — retrying ({attempt}/{max_attempts}) • Esc to interrupt")
}

/// Slugifies the first non-empty line of an approved plan for its saved
/// filename — a local copy of `orchestration::memory_skill::slugify`'s
/// lowercase/dash logic (that one is private to mint-core, so duplicating
/// ~15 lines here is simpler than plumbing a new public export for this one
/// caller). Only ASCII letters/digits survive, same limitation the skill
/// slugs already have, so an all-Thai plan falls back to just the timestamp.
fn slugify_plan_title(plan: &str) -> String {
    let first_line = plan
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("plan")
        .trim_start_matches(['#', '-', '*'])
        .trim();
    let mut slug = String::new();
    let mut last_was_dash = false;
    for ch in first_line.chars().take(60) {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_was_dash = false;
        } else if !last_was_dash && !slug.is_empty() {
            slug.push('-');
            last_was_dash = true;
        }
    }
    if slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "plan".to_string()
    } else {
        slug
    }
}

/// Persists an approved plan to `<root>/.agents/plans/<timestamp>-<slug>.md`,
/// mirroring the `.agents/skills/<slug>/SKILL.md` convention
/// `orchestration::memory_skill::auto_write_skill` already uses in
/// mint-core — giving plans the same "reopen it later" durability Claude
/// Code's own `~/.claude/plans/*.md` files have, scoped per-workspace
/// instead of globally.
fn save_plan_file(root: &Path, plan: &str) -> io::Result<std::path::PathBuf> {
    let plans_dir = root.join(".agents").join("plans");
    std::fs::create_dir_all(&plans_dir)?;
    let timestamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let slug = slugify_plan_title(plan);
    let path = plans_dir.join(format!("{timestamp}-{slug}.md"));
    std::fs::write(&path, plan)?;
    Ok(path)
}

fn tui_persistable_approval(
    tui: &crate::interactive::TuiHandle,
    tool: &str,
    subject: &str,
    title: &str,
    body: String,
    root: &Path,
    permission_rules: &mut Vec<PermissionRule>,
) -> ApprovalOutcome {
    if let Some(decision) = permission_decision_for(permission_rules, tool, subject, root) {
        return match decision {
            PermissionDecision::Allow => ApprovalOutcome::Approved,
            PermissionDecision::Deny => ApprovalOutcome::Denied,
        };
    }
    match tui.choose(
        title,
        body,
        vec![
            "Yes".into(),
            "Yes, allow for this session".into(),
            "No".into(),
        ],
    ) {
        Some(0) => ApprovalOutcome::Approved,
        Some(1) => {
            permission_rules.push(PermissionRule {
                tool: tool.to_owned(),
                pattern: subject.to_owned(),
                decision: PermissionDecision::Allow,
                project_root: None,
            });
            ApprovalOutcome::Approved
        }
        _ => ApprovalOutcome::Denied,
    }
}

pub(crate) fn tui_approval(
    tui: &crate::interactive::TuiHandle,
    approval: &AgentApproval,
    root: &Path,
    permission_rules: &mut Vec<PermissionRule>,
) -> Result<ApprovalOutcome, String> {
    let yes_no = |title: &str, body: String| match tui.choose(
        title,
        body,
        vec!["Approve".into(), "Deny".into()],
    ) {
        Some(0) => ApprovalOutcome::Approved,
        _ => ApprovalOutcome::Denied,
    };
    Ok(match approval {
        AgentApproval::SkillWrite { path, diff, .. } => {
            tui.record_tool_diff("skill_write", path, diff);
            yes_no(
                "Save skill?",
                format!("Changes instructions used in future tasks.\nPath: {path}\n\n{diff}"),
            )
        }
        AgentApproval::WriteFile { path, diff, .. } => {
            tui.record_tool_diff("write_file", path, diff);
            tui_persistable_approval(
                tui,
                "write_file",
                path,
                "Create file",
                format!("Path: {path}\n\n{diff}"),
                root,
                permission_rules,
            )
        }
        AgentApproval::ApplyPatch { path, diff, .. } => {
            tui.record_tool_diff("apply_patch", path, diff);
            tui_persistable_approval(
                tui,
                "apply_patch",
                path,
                "Update file",
                format!("Path: {path}\n\n{diff}"),
                root,
                permission_rules,
            )
        }
        AgentApproval::RunShell {
            command,
            mode,
            background,
        } => tui_persistable_approval(
            tui,
            "run_shell",
            command,
            "Local shell command",
            format!(
                "Command: {command}\nMode: {mode}\nBackground: {}",
                if *background { "yes" } else { "no" }
            ),
            root,
            permission_rules,
        ),
        AgentApproval::NoteWrite { path, .. } => tui_persistable_approval(
            tui,
            "note_write",
            path,
            "Create note",
            format!("Path: {path}"),
            root,
            permission_rules,
        ),
        AgentApproval::McpTool {
            server,
            tool,
            arguments,
        } => {
            let body = format!("Server: {server}\nTool: {tool}\nArguments: {arguments}");
            if tui.choose(
                "MCP tool call",
                body,
                vec![format!("Allow all tools on {server}"), "No".into()],
            ) == Some(0)
            {
                ApprovalOutcome::Intercepted(mint_core::MCP_ALLOW_ALL_SENTINEL.to_owned())
            } else {
                ApprovalOutcome::Denied
            }
        }
        AgentApproval::UserApproval { title, prompt } => yes_no(title, prompt.to_owned()),
        AgentApproval::EnterPlanMode { reason } => {
            let outcome = yes_no("Enter plan mode?", reason.to_owned());
            if outcome == ApprovalOutcome::Approved {
                tui.set_plan_mode(true);
            }
            outcome
        }
        AgentApproval::ExitPlanMode { plan } => {
            let (choice, plan_title) = tui.review_plan_popup(plan);
            let outcome = match choice {
                Some(0) => ApprovalOutcome::Approved,
                Some(1) => match tui.prompt_text(
                    "Plan feedback",
                    "Tell Mint what to change or add in this plan",
                ) {
                    Some(feedback) if !feedback.trim().is_empty() => {
                        ApprovalOutcome::Intercepted(feedback.trim().to_owned())
                    }
                    _ => ApprovalOutcome::Denied,
                },
                _ => ApprovalOutcome::Denied,
            };
            if outcome == ApprovalOutcome::Approved {
                tui.set_plan_mode(false);
                match save_plan_file(root, plan) {
                    Ok(path) => tui.push_notice(format!(
                        "✓ Proceeded with {plan_title} · saved to {}",
                        path.display()
                    )),
                    Err(error) => {
                        tui.push_notice(format!("✓ Proceeded with {plan_title}"));
                        tui.push_notice(format!("Could not save plan: {error}"));
                    }
                }
            }
            outcome
        }
        AgentApproval::AskUser {
            question,
            options,
            header,
            multi_select,
            questions,
        } => {
            let items = if !questions.is_empty() {
                questions.clone()
            } else {
                vec![mint_core::AskUserQuestion {
                    question: question.clone(),
                    options: options.clone(),
                    header: header.clone(),
                    multi_select: *multi_select,
                }]
            };
            tui.prompt_ask_user(items)
                .map(ApprovalOutcome::Intercepted)
                .unwrap_or(ApprovalOutcome::Denied)
        }
    })
}

pub(crate) fn mcp_progress_notes(event: &AgentProgress) -> Option<Vec<String>> {
    Some(match event {
        AgentProgress::ToolDiscovery {
            server,
            tool,
            message,
        } => vec![format!("[MCP discovery {server}/{tool}] {message}")],
        AgentProgress::DeviceState {
            server,
            tool,
            update,
            ..
        } => vec![format!(
            "[Device {server}/{tool}] {:?}: {} (target {}, actual {})",
            update.state, update.message, update.target, update.actual
        )],
        AgentProgress::ToolProgress {
            server,
            tool,
            update,
            ..
        } => {
            let detail = update
                .total
                .map(|total| format!("{:.0}%", update.progress / total * 100.0))
                .unwrap_or_else(|| format!("{}s", update.elapsed_secs));
            vec![format!(
                "[MCP {server}/{tool}] {detail} {}",
                update.message.as_deref().unwrap_or_default()
            )]
        }
        AgentProgress::ExecutionUpdate { executions, .. } => executions
            .iter()
            .map(|e| {
                let kind = if e.check { "Check" } else { "Command" };
                let state_str = match e.state {
                    ExecutionState::Succeeded => {
                        format!(
                            "{}Succeeded{RESET}",
                            crate::terminal_theme::ANSI_ACCENT_BOLD
                        )
                    }
                    ExecutionState::Failed => {
                        format!("{}Failed{RESET}", crate::terminal_theme::ANSI_ERROR_BOLD)
                    }
                    ExecutionState::Running => {
                        format!("{}Running{RESET}", crate::terminal_theme::ANSI_BLUE_BOLD)
                    }
                    ExecutionState::Cancelled => {
                        format!("{DIM}Cancelled{RESET}")
                    }
                    ExecutionState::Unknown => {
                        format!("{}Unknown{RESET}", crate::terminal_theme::ANSI_WARNING_BOLD)
                    }
                };
                let exit = e
                    .exit_code
                    .map(|c| {
                        if c == 0 {
                            format!(" · {DIM}exit {c}{RESET}")
                        } else {
                            format!(" · {RED}exit {c}{RESET}")
                        }
                    })
                    .unwrap_or_default();
                let job = e
                    .job_id
                    .as_ref()
                    .map(|j| format!(" · {DIM}job {j}{RESET}"))
                    .unwrap_or_default();
                format!("[{kind}] {state_str} · {}{exit}{job}", e.command)
            })
            .collect(),
        AgentProgress::ToolArtifacts {
            artifacts,
            warnings,
            ..
        } => {
            let mut notes = artifacts
                .iter()
                .map(|artifact| {
                    let location = artifact.uri.clone().unwrap_or_else(|| {
                        mint_core::integrations::mcp_result::artifact_directory()
                            .unwrap_or_default()
                            .join(&artifact.id)
                            .display()
                            .to_string()
                    });
                    let tag = match artifact.server.as_str() {
                        "browser" => "Screenshot".into(),
                        "view_image" => "Viewed image".into(),
                        "cli_image" => "Image".into(),
                        other if !other.is_empty() => format!("MCP {other}"),
                        _ => format!("MCP {}", artifact.kind),
                    };
                    format!("[{tag}] {}: {location}", artifact.name)
                })
                .collect::<Vec<_>>();
            notes.extend(
                warnings
                    .iter()
                    .map(|warning| format!("[Warning] {warning}")),
            );
            notes
        }
        _ => return None,
    })
}

pub(crate) fn publish_mcp_progress(
    tui: Option<&crate::interactive::TuiHandle>,
    event: &AgentProgress,
) -> bool {
    // In Full-Screen TUI, executions are already rendered as interactive ToolActivity cards.
    // Suppress redundant [Command]/[Check] text notices in TUI while preserving them for Classic CLI.
    if tui.is_some() && matches!(event, AgentProgress::ExecutionUpdate { .. }) {
        return false;
    }
    let Some(notes) = mcp_progress_notes(event) else {
        return false;
    };
    for note in notes {
        if let Some(tui) = tui {
            // Part of the tool activity, so it folds with the turn.
            tui.push_activity_notice(note);
        } else {
            println!("{note}");
        }
    }
    true
}

pub(crate) fn run_summary_lines(
    summary: &mint_core::orchestration::RunTelemetrySummary,
) -> Vec<String> {
    let failed_tools: Vec<_> = summary
        .tool_timeline
        .iter()
        .filter(|record| !record.success)
        .collect();
    let outcome = match summary.outcome.as_str() {
        "FAILED" => format!("{RED}✗ Failed{RESET}"),
        "BLOCKED" => format!("{YELLOW}○ Blocked{RESET}"),
        "UNVERIFIED" => format!("{YELLOW}? Unverified{RESET}"),
        "ROLLED_BACK" => format!("{YELLOW}↺ Rolled back{RESET}"),
        _ if !failed_tools.is_empty() => format!(
            "{YELLOW}⚠ Completed with {} previous failure{}{RESET}",
            failed_tools.len(),
            if failed_tools.len() == 1 { "" } else { "s" }
        ),
        "VERIFIED" => format!("{GREEN}✓ Verified{RESET}"),
        _ => format!("{GREEN}✓ Completed{RESET}"),
    };
    let file_count = summary.files_changed.len();
    let mut lines = vec![format!(
        "  {outcome} {DIM}in {:.1}s · {} tool{} · {} file{} changed{RESET}",
        summary.duration_secs,
        summary.tool_calls_count,
        if summary.tool_calls_count == 1 {
            ""
        } else {
            "s"
        },
        file_count,
        if file_count == 1 { "" } else { "s" },
    )];

    if file_count > 0 {
        let mut names: Vec<String> = summary
            .files_changed
            .iter()
            .take(6)
            .map(|path| display_tool_target(path))
            .collect();
        if file_count > names.len() {
            names.push(format!("+{} more", file_count - names.len()));
        }
        lines.push(format!("    {DIM}└ {}{RESET}", names.join(", ")));
    }
    for record in failed_tools.into_iter().take(3) {
        let target = if record.target.is_empty() {
            record.action.clone()
        } else {
            format!("{} [{}]", record.action, truncate_line(&record.target, 72))
        };
        lines.push(format!("    {RED}└ {target} failed{RESET}"));
    }
    lines
}

pub async fn run_code_agent_with_options(
    task: &str,
    root: &Path,
    config: &MintConfig,
    image_data_uri: Option<String>,
    video_data_uri: Option<String>,
    options: AgentOptions,
    queued_out: Arc<Mutex<Vec<String>>>,
    draft_out: Arc<Mutex<Option<String>>>,
) -> Result<AgentResult> {
    let target_chat_id = options.chat_id.as_deref().unwrap_or(CHAT_CLI_ID);
    let receipt = crate::image::prepare_attachments(
        config,
        target_chat_id,
        task,
        image_data_uri.as_deref(),
        video_data_uri.as_deref(),
        options.image_name.as_deref(),
    )
    .await?;
    if receipt.is_some()
        && let Some(tui) = &options.tui
    {
        tui.set_notice("Attachments saved to Library");
    }
    let started_at = Instant::now();
    crate::interactive::clear_last_thought();
    if let Some(tui) = &options.tui {
        tui.reset_thoughts();
    }
    let thinking_verb = random_thinking_verb();
    let approval_active = Arc::new(AtomicBool::new(false));
    let agent_done = Arc::new(AtomicBool::new(false));
    // Number of tools between start and finish — tells the periodic timer
    // below not to overwrite the live status with "Thinking (Xs)…" text
    // while any tool (e.g. a shell command) is still in flight. A count is
    // needed because parallel tools may finish at different times.
    let tool_running = Arc::new(AtomicUsize::new(0));
    let live_status = Arc::new(Mutex::new(LiveStatus::default()));
    {
        use crossterm::tty::IsTty;
        if let Ok(mut status) = live_status.lock() {
            status.tui = options.tui.clone();
        }
        if options.queueing
            && options.tui.is_none()
            && !options.fast_mode
            && io::stdout().is_tty()
            && io::stdin().is_tty()
            && let Ok(mut status) = live_status.lock()
        {
            status.queue_enabled = true;
            status.accepting_input = true;
            status.model_label = crate::active_model(&config.ai_provider, config).to_string();
            status.path_label = crate::interactive::format_path_with_tilde(root);
            status.plan_mode = options.plan_mode;
        }
    }
    let approve_approval_active = Arc::clone(&approval_active);
    let approve_live_status = Arc::clone(&live_status);
    // Seeded from disk, then grown in-memory as the user picks "Always allow"
    // during this run, so a rule added mid-run is honored immediately without
    // waiting for a fresh process start.
    let mut permission_rules = config.permission_rules.clone();

    let approve_cb = |approval: &AgentApproval| -> Result<ApprovalOutcome, String> {
        approve_approval_active.store(true, Ordering::Relaxed);
        if let Some(tui) = &options.tui {
            let result = tui_approval(tui, approval, root, &mut permission_rules);
            approve_approval_active.store(false, Ordering::Relaxed);
            return result;
        }
        // Synchronous, not polled: `wait_for_escape_interrupt` holds raw
        // mode continuously while the queueing box is live (see its docs),
        // and only reacts to `approval_active` on its next ~15ms tick. Every
        // print below needs cooked mode's `\n` → `\r\n` translation *before*
        // it happens, not up to a tick later, so this closure — which knows
        // exactly when it's about to print — drops raw mode itself instead
        // of waiting to be noticed.
        let _ = crossterm::terminal::disable_raw_mode();
        if let Ok(mut status) = approve_live_status.lock() {
            clear_live_status(&mut status);
        }

        struct ApprovalGuard(Arc<AtomicBool>);
        impl Drop for ApprovalGuard {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Relaxed);
            }
        }
        let _guard = ApprovalGuard(Arc::clone(&approve_approval_active));

        match approval {
            AgentApproval::SkillWrite { path, diff, .. } => {
                let (additions, deletions) = diff_stats(diff);
                print_diff_header("Save skill", path, additions, deletions);
                print_colored_diff(diff);
                Ok(
                    if confirm_pausing_interrupt(
                        "Save these instructions for future tasks?",
                        &approve_approval_active,
                    ) {
                        ApprovalOutcome::Approved
                    } else {
                        ApprovalOutcome::Denied
                    },
                )
            }
            AgentApproval::WriteFile { path, diff, .. } => confirm_with_persistence(
                "write_file",
                path,
                root,
                &mut permission_rules,
                &approve_approval_active,
                || {
                    let (additions, deletions) = diff_stats(diff);
                    print_diff_header("Create", path, additions, deletions);
                    print_colored_diff(diff);
                },
            ),
            AgentApproval::ApplyPatch { path, diff, .. } => confirm_with_persistence(
                "apply_patch",
                path,
                root,
                &mut permission_rules,
                &approve_approval_active,
                || {
                    let (additions, deletions) = diff_stats(diff);
                    print_diff_header("Update", path, additions, deletions);
                    print_colored_diff(diff);
                },
            ),
            AgentApproval::RunShell {
                command,
                mode,
                background,
            } => confirm_with_persistence(
                "run_shell",
                command,
                root,
                &mut permission_rules,
                &approve_approval_active,
                || {
                    print_approval_card(
                        if *background {
                            "Local Shell Command (background)"
                        } else {
                            "Local Shell Command"
                        },
                        &[("Command", command), ("Mode", mode)],
                    );
                },
            ),
            AgentApproval::NoteWrite { path, .. } => confirm_with_persistence(
                "note_write",
                path,
                root,
                &mut permission_rules,
                &approve_approval_active,
                || {
                    print_approval_card("Note Creation", &[("Path", path)]);
                },
            ),
            AgentApproval::McpTool {
                server,
                tool,
                arguments,
            } => {
                let formatted_args = arguments.to_string();
                let mut fields = vec![("Server", server.as_str()), ("Tool", tool.as_str())];
                if !formatted_args.is_empty() && formatted_args != "{}" && formatted_args != "null"
                {
                    fields.push(("Arguments", &formatted_args));
                }
                print_approval_card("MCP Tool Call", &fields);

                // Two choices, per design: allow the whole server (persisted to
                // `allowedMcpTools` — it never prompts again), or no. Free text
                // still falls through to the agent as feedback.
                let allow_label = format!("Allow all tools on \"{server}\" (*)");
                let options = vec![
                    AskUserOption {
                        label: allow_label.clone(),
                        description: Some(
                            "Persist — future calls to this server run without asking".into(),
                        ),
                        recommended: false,
                    },
                    AskUserOption {
                        label: "No".into(),
                        description: None,
                        recommended: false,
                    },
                ];
                match run_option_picker(&options)? {
                    ApprovalOutcome::Intercepted(l) if l == allow_label => Ok(
                        ApprovalOutcome::Intercepted(mint_core::MCP_ALLOW_ALL_SENTINEL.to_string()),
                    ),
                    ApprovalOutcome::Intercepted(l) if l == "No" => Ok(ApprovalOutcome::Denied),
                    other => Ok(other),
                }
            }
            AgentApproval::UserApproval { title, prompt } => {
                print_approval_card(
                    "Security Authorization",
                    &[("Title", title), ("Detail", prompt)],
                );
                if confirm_pausing_interrupt("Approve this request?", &approve_approval_active) {
                    Ok(ApprovalOutcome::Approved)
                } else {
                    Ok(ApprovalOutcome::Denied)
                }
            }
            AgentApproval::EnterPlanMode { reason } => {
                print_approval_card("Enter Plan Mode?", &[("Reason", reason)]);
                plan_mode_option_picker("Yes, switch to plan mode", "No, proceed directly")
            }
            AgentApproval::ExitPlanMode { plan } => {
                print_approval_card("Review Plan", &[("Plan", plan)]);
                let outcome = plan_mode_option_picker(
                    "Yes, approve and start implementing",
                    "No, keep planning",
                );
                if matches!(outcome, Ok(ApprovalOutcome::Approved)) {
                    match save_plan_file(root, plan) {
                        Ok(path) => println!("  {DIM}Plan saved to: {}{RESET}\n", path.display()),
                        Err(e) => {
                            println!("  {}Could not save plan file:{RESET} {e}\n", crate::WARN)
                        }
                    }
                }
                outcome
            }
            AgentApproval::AskUser {
                question,
                options,
                header,
                multi_select,
                questions,
            } => {
                let ask_single = |q: &str,
                                  opts: &[mint_core::AskUserOption],
                                  hdr: Option<&str>,
                                  multi: bool|
                 -> Result<ApprovalOutcome, String> {
                    if opts.is_empty() {
                        print_ask_user_header(q, hdr, "Enter to submit · Esc to decline");
                        print!("  Answer (leave empty to decline): ");
                        let _ = io::stdout().flush();
                        let mut answer = String::new();
                        match std::io::stdin().read_line(&mut answer) {
                            Ok(_) => {
                                let trimmed = answer.trim();
                                if trimmed.is_empty() {
                                    Ok(ApprovalOutcome::Denied)
                                } else {
                                    Ok(ApprovalOutcome::Intercepted(trimmed.to_owned()))
                                }
                            }
                            Err(error) => Err(error.to_string()),
                        }
                    } else if multi {
                        print_ask_user_header(
                            q,
                            hdr,
                            "Enter to select · Space to toggle · \u{2191}/\u{2193} to navigate · Esc to cancel",
                        );
                        run_multi_option_picker(opts)
                    } else {
                        print_ask_user_header(
                            q,
                            hdr,
                            "Enter to select · \u{2191}/\u{2193} to navigate · Esc to cancel",
                        );
                        run_option_picker(opts)
                    }
                };

                if questions.len() > 1 {
                    let total = questions.len();
                    let mut answers: Vec<Option<String>> = vec![None; total];
                    let mut idx = 0usize;
                    let mut cancelled = false;
                    while idx < total {
                        let q = &questions[idx];
                        let step_header = match q.header.as_deref().filter(|h| !h.trim().is_empty())
                        {
                            Some(h) => format!("({}/{total}) {h}", idx + 1),
                            None => format!("Question {}/{total}", idx + 1),
                        };
                        match ask_single(
                            &q.question,
                            &q.options,
                            Some(&step_header),
                            q.multi_select,
                        )? {
                            ApprovalOutcome::Intercepted(ans) => {
                                answers[idx] = Some(ans);
                                idx += 1;
                            }
                            ApprovalOutcome::Approved => {
                                answers[idx] = Some("Approved".to_string());
                                idx += 1;
                            }
                            ApprovalOutcome::Denied => {
                                if idx == 0 {
                                    cancelled = true;
                                    break;
                                }
                                // Esc on Q2+ steps back to previous question
                                idx -= 1;
                            }
                        }
                    }
                    if cancelled || answers.iter().all(Option::is_none) {
                        Ok(ApprovalOutcome::Denied)
                    } else {
                        let pairs: Vec<serde_json::Value> = questions
                            .iter()
                            .zip(answers)
                            .map(|(q, a)| {
                                serde_json::json!({
                                    "question": q.question,
                                    "answer": a.unwrap_or_else(|| "Declined".to_string()),
                                })
                            })
                            .collect();
                        Ok(ApprovalOutcome::Intercepted(
                            serde_json::to_string(&pairs).unwrap_or_default(),
                        ))
                    }
                } else {
                    let header = header.as_deref().filter(|h| !h.trim().is_empty());
                    ask_single(question, options, header, *multi_select)
                }
            }
        }
    };
    let timer_live_status = Arc::clone(&live_status);
    let timer_agent_done = Arc::clone(&agent_done);
    let timer_approval_active = Arc::clone(&approval_active);
    let timer_tool_running = Arc::clone(&tool_running);
    let timer_started_at = started_at;
    if !options.fast_mode {
        tokio::spawn(async move {
            loop {
                if timer_agent_done.load(Ordering::Relaxed) {
                    break;
                }
                if !timer_approval_active.load(Ordering::Relaxed)
                    && let Ok(mut status) = timer_live_status.lock()
                {
                    // Re-check after acquiring the lock: `on_chunk` may have
                    // flipped `agent_done` and started printing the final
                    // answer while this tick was blocked waiting for the
                    // same mutex. Bail without touching `status` rather than
                    // resurrecting the live region underneath that print.
                    if timer_agent_done.load(Ordering::Relaxed) {
                        break;
                    }
                    if timer_tool_running.load(Ordering::Relaxed) == 0 {
                        status.thinking = Some(if let Some(started) = status.compaction_started {
                            compaction_label(started.elapsed())
                        } else if let Some((attempt, max_attempts)) = status.waiting_for_network {
                            waiting_for_network_label(attempt, max_attempts)
                        } else {
                            let context_suffix = context_pct_suffix(status.context_pct);
                            let tokens_suffix = live_tokens_suffix(&status);
                            format!(
                                "{thinking_verb} ({}{tokens_suffix}{context_suffix} • Esc to interrupt)",
                                format_elapsed(timer_started_at.elapsed())
                            )
                        });
                    }
                    render_live_status(&mut status);
                }
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
        });
    }
    let progress_live_status = Arc::clone(&live_status);
    let progress_approval_active = Arc::clone(&approval_active);
    let progress_tool_running = Arc::clone(&tool_running);
    // Built fresh per turn from the config passed in, so a token generated or
    // cleared via `/avatar` mid-session takes effect on the very next turn
    // without restarting `mint`. The tradeoff: cross-turn cooldown state
    // (see `AvatarBridge`) resets every turn instead of persisting across
    // the whole CLI session the way the Tauri desktop app's `.manage()`'d
    // instance does — acceptable since cooldowns only matter for rapid tool
    // calls *within* one turn anyway.
    let avatar_bridge = mint_core::avatar_bridge::AvatarBridge::new(
        mint_core::avatar_bridge::AvatarBridgeConfig::from_mint_config(config),
    );
    let progress_cb = |progress: AgentProgress| {
        if !options.fast_mode
            && let Some(tui) = &options.tui
        {
            tui.tool_progress(&progress);
        }
        avatar_bridge.on_agent_progress(&progress);
        if publish_mcp_progress(options.tui.as_ref(), &progress) {
            return;
        }
        match progress {
            AgentProgress::Thinking {
                elapsed_secs,
                agent_name,
                model_name,
                context_pct,
                tokens_used,
                input_tokens,
                generated_tokens,
                estimated_tokens,
            } => {
                if !options.fast_mode
                    && !progress_approval_active.load(Ordering::Relaxed)
                    && progress_tool_running.load(Ordering::Relaxed) == 0
                    && let Ok(mut status) = progress_live_status.lock()
                {
                    status.context_pct = context_pct;
                    status.tokens_used = tokens_used;
                    status.input_tokens = input_tokens;
                    status.generated_tokens = generated_tokens;
                    status.estimated_tokens = estimated_tokens;
                    status.active_tool_started = None;
                    // Re-derive the animation rate from this real data point
                    // every time one arrives (cumulative generated tokens /
                    // elapsed turn time so far) — see
                    // `projected_generated_tokens`'s docs for why the ticker
                    // extrapolates from here instead of just displaying
                    // `generated_tokens` and freezing between steps.
                    let turn_elapsed = started_at.elapsed().as_secs_f64();
                    status.tokens_rate = if turn_elapsed > 0.0 {
                        generated_tokens as f64 / turn_elapsed
                    } else {
                        0.0
                    };
                    status.tokens_used_at = Some(Instant::now());
                    status.waiting_for_network = None;
                    let context_suffix = context_pct_suffix(context_pct);
                    let tokens_suffix = live_tokens_suffix(&status);
                    let label = if let (Some(a), Some(m)) = (agent_name, model_name) {
                        format!(
                            "{} ({}) is {} ({}{tokens_suffix}{context_suffix} • Esc to interrupt)",
                            a,
                            m,
                            thinking_verb.to_lowercase(),
                            format_elapsed(Duration::from_secs(elapsed_secs))
                        )
                    } else {
                        format!(
                            "{thinking_verb} ({}{tokens_suffix}{context_suffix} • Esc to interrupt)",
                            format_elapsed(Duration::from_secs(elapsed_secs))
                        )
                    };
                    status.thinking = Some(label);
                    render_live_status(&mut status);
                }
            }
            AgentProgress::ContextCompaction {
                subagent,
                status: phase,
                message,
            } => {
                if !options.fast_mode
                    && let Ok(mut status) = progress_live_status.lock()
                {
                    update_context_compaction(
                        &mut status,
                        &phase,
                        subagent.as_deref(),
                        Instant::now(),
                    );
                    if subagent.is_none() {
                        if phase == "started" {
                            status.thinking = Some(compaction_label(Duration::ZERO));
                        } else {
                            print_timeline_note(&mut status, &message, started_at.elapsed(), None);
                            status.context_pct = None;
                            status.thinking =
                                Some(if let Some(started) = status.compaction_started {
                                    compaction_label(started.elapsed())
                                } else {
                                    format!(
                                        "{thinking_verb} ({} • Esc to interrupt)",
                                        format_elapsed(started_at.elapsed())
                                    )
                                });
                        }
                    }
                    render_live_status(&mut status);
                }
            }
            AgentProgress::WaitingForNetwork {
                attempt,
                max_attempts,
            } => {
                if !options.fast_mode
                    && !progress_approval_active.load(Ordering::Relaxed)
                    && progress_tool_running.load(Ordering::Relaxed) == 0
                    && let Ok(mut status) = progress_live_status.lock()
                {
                    status.waiting_for_network = Some((attempt, max_attempts));
                    status.thinking = Some(waiting_for_network_label(attempt, max_attempts));
                    render_live_status(&mut status);
                }
            }
            AgentProgress::Thought { thought, subagent } => {
                if subagent.is_some() {
                    if let Some(tui) = &options.tui {
                        tui.tool_progress(&AgentProgress::Thought { thought, subagent });
                    }
                } else if !options.fast_mode
                    && !progress_approval_active.load(Ordering::Relaxed)
                    && let Ok(mut status) = progress_live_status.lock()
                {
                    commit_activity_snapshot_if_idle(
                        &mut status,
                        progress_tool_running.load(Ordering::Relaxed),
                    );
                    let elapsed = started_at.elapsed();
                    print_timeline_note(&mut status, &thought, elapsed, None);
                    status.thinking = None;
                    status.waiting_for_network = None;
                    render_live_status(&mut status);
                }
            }
            AgentProgress::ThinkingDelta {
                id,
                delta,
                elapsed_ms,
                subagent,
            } => {
                if subagent.is_some() {
                    if let Some(tui) = &options.tui {
                        tui.tool_progress(&AgentProgress::ThinkingDelta {
                            id,
                            delta,
                            elapsed_ms,
                            subagent,
                        });
                    }
                } else if !options.fast_mode {
                    let elapsed = Duration::from_millis(elapsed_ms);
                    let elapsed_str = crate::interactive::format_thought_elapsed(elapsed);
                    crate::interactive::append_thought_delta(&id, &delta, &elapsed_str);
                    if let Some(tui) = &options.tui {
                        tui.append_thought_delta(&id, &delta, elapsed);
                    }
                }
            }
            AgentProgress::ExtendedThinking {
                id,
                thought,
                elapsed_ms,
                subagent,
            } => {
                if subagent.is_some() {
                    if let Some(tui) = &options.tui {
                        tui.tool_progress(&AgentProgress::ExtendedThinking {
                            id,
                            thought,
                            elapsed_ms,
                            subagent,
                        });
                    }
                } else if !options.fast_mode
                    && !progress_approval_active.load(Ordering::Relaxed)
                    && let Ok(mut status) = progress_live_status.lock()
                {
                    commit_activity_snapshot_if_idle(
                        &mut status,
                        progress_tool_running.load(Ordering::Relaxed),
                    );
                    let elapsed = elapsed_ms
                        .map(Duration::from_millis)
                        .unwrap_or_else(|| started_at.elapsed());
                    print_extended_thinking(&mut status, &thought, elapsed, id.as_deref());
                    status.thinking = None;
                    status.waiting_for_network = None;
                    render_live_status(&mut status);
                }
            }
            AgentProgress::ToolStart {
                action,
                input,
                subagent,
                ..
            } => {
                progress_tool_running.fetch_add(1, Ordering::Relaxed);
                if !options.fast_mode
                    && (options.tui.is_some() || !progress_approval_active.load(Ordering::Relaxed))
                {
                    if let Ok(mut status) = progress_live_status.lock() {
                        status.active_tool_started = Some(std::time::Instant::now());
                    }
                    if let Some(subagent_name) = subagent {
                        // A tool call happening *inside* a running subagent's own
                        // nested loop (tagged by `dispatch_one_subagent`) — render
                        // it as one indented line under the `[dispatch_subagent]
                        // Dispatching to subagent: ...` line already pushed when
                        // the dispatch itself started, rather than merging it into
                        // `status.explored`/`status.activities` where it'd be
                        // indistinguishable from the top-level agent's own calls.
                        let inner = explored_action_label(&action, &input)
                            .map(|explored| explored.as_label())
                            .unwrap_or_else(|| generic_tool_label(&action, &input).1);
                        if let Ok(mut status) = progress_live_status.lock() {
                            status.thinking = None;
                            status.waiting_for_network = None;
                            status.tasks.push(TaskEntry {
                                label: format!("│   ├── [{CYAN}{subagent_name}{RESET}] {inner}"),
                                output: Vec::new(),
                            });
                            render_live_status(&mut status);
                        }
                        return;
                    }
                    if (action == "create_plan" || action == "update_plan")
                        && let Some(steps) = extract_plan_steps(&input)
                    {
                        if let Ok(mut status) = progress_live_status.lock() {
                            status.thinking = None;
                            status.waiting_for_network = None;
                            status.plan_steps = steps;
                            render_live_status(&mut status);
                        }
                        return;
                    }
                    if action == "read_file"
                        && let Some(skill_name) = input
                            .get("skill_name")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned)
                            .or_else(|| {
                                input
                                    .get("path")
                                    .and_then(|v| v.as_str())
                                    .and_then(skill_name_for_read_path)
                            })
                    {
                        if let Ok(mut status) = progress_live_status.lock() {
                            status.thinking = None;
                            status.waiting_for_network = None;
                            status.tasks.push(TaskEntry {
                                label: format!("Reading skill: {skill_name}"),
                                output: Vec::new(),
                            });
                            render_live_status(&mut status);
                        }
                        return;
                    }
                    if let Some(label) = explored_action_label(&action, &input) {
                        if let Ok(mut status) = progress_live_status.lock() {
                            status.thinking = None;
                            status.waiting_for_network = None;
                            status.explored.push(label);
                            render_live_status(&mut status);
                        }
                        return;
                    }

                    let (is_activity, label) = generic_tool_label(&action, &input);

                    if let Ok(mut status) = progress_live_status.lock() {
                        status.thinking = None;
                        status.waiting_for_network = None;
                        if is_activity {
                            status.activities.push(label);
                        } else {
                            status.tasks.push(label.into());
                        }
                        render_live_status(&mut status);
                    }
                }
            }
            AgentProgress::ToolEnd {
                action,
                input,
                result,
                subagent,
                ..
            } => {
                let remaining = progress_tool_running
                    .try_update(Ordering::Relaxed, Ordering::Relaxed, |running| {
                        Some(running.saturating_sub(1))
                    })
                    .unwrap_or(0)
                    .saturating_sub(1);
                if !options.fast_mode
                    && (options.tui.is_some() || !progress_approval_active.load(Ordering::Relaxed))
                {
                    if remaining == 0
                        && let Ok(mut status) = progress_live_status.lock()
                    {
                        status.active_tool_started = None;
                    }
                    if subagent.is_some() {
                        // Nested call inside a subagent finished — the ToolStart
                        // line already shown covers it; only the command-output
                        // preview below (which every caller, nested or not,
                        // benefits from seeing) still applies.
                        if command_was_run(&result)
                            && let Some(commands) = ran_command_labels(&action, &input)
                            && let Ok(mut status) = progress_live_status.lock()
                        {
                            status.thinking = None;
                            status.waiting_for_network = None;
                            let preview = command_output_preview(&result);
                            let last_index = commands.len().saturating_sub(1);
                            let prefix = subagent.as_deref().unwrap_or("");
                            for (index, cmd) in commands.into_iter().enumerate() {
                                status.tasks.push(TaskEntry {
                                    label: format!(
                                        "│   └── [{CYAN}{prefix}{RESET}] Finished command: `{}`",
                                        cmd
                                    ),
                                    output: if index == last_index {
                                        preview.clone()
                                    } else {
                                        Vec::new()
                                    },
                                });
                            }
                            render_live_status(&mut status);
                        }
                    } else if action == "create_plan" || action == "update_plan" {
                        if let Some(steps) = extract_plan_steps(&input)
                            && let Ok(mut status) = progress_live_status.lock()
                        {
                            status.thinking = None;
                            status.waiting_for_network = None;
                            status.plan_steps = steps;
                            render_live_status(&mut status);
                        }
                    } else if command_was_run(&result)
                        && let Some(commands) = ran_command_labels(&action, &input)
                        && let Ok(mut status) = progress_live_status.lock()
                    {
                        status.thinking = None;
                        status.waiting_for_network = None;
                        let preview = command_output_preview(&result);
                        let last_index = commands.len().saturating_sub(1);
                        for (index, cmd) in commands.into_iter().enumerate() {
                            status.tasks.push(TaskEntry {
                                label: format!("Finished command: `{}`", cmd),
                                output: if index == last_index {
                                    preview.clone()
                                } else {
                                    Vec::new()
                                },
                            });
                        }
                        render_live_status(&mut status);
                    } else if action == "read_file"
                        && let Some(skill_name) = input
                            .get("skill_name")
                            .and_then(|v| v.as_str())
                            .map(str::to_owned)
                            .or_else(|| {
                                input
                                    .get("path")
                                    .and_then(|v| v.as_str())
                                    .and_then(skill_name_for_read_path)
                            })
                        && let Ok(mut status) = progress_live_status.lock()
                    {
                        status.thinking = None;
                        status.waiting_for_network = None;
                        if let Some(task) = status
                            .tasks
                            .iter_mut()
                            .rev()
                            .find(|task| task.label == format!("Reading skill: {skill_name}"))
                        {
                            task.label = skill_read_label(&skill_name, &result);
                            task.output = command_output_preview(&result);
                        }
                        render_live_status(&mut status);
                    } else if action == "memory_recall" {
                        let skill_names = skill_names_from_memory_recall(&result);
                        if !skill_names.is_empty()
                            && let Ok(mut status) = progress_live_status.lock()
                        {
                            status.thinking = None;
                            status.waiting_for_network = None;
                            for name in skill_names {
                                status.tasks.push(TaskEntry {
                                    label: format!("Found skill: {name}"),
                                    output: Vec::new(),
                                });
                            }
                            render_live_status(&mut status);
                        }
                    }
                }
                // Parse web search sources from the result and store them for display
                if action == "web_search"
                    && !result.starts_with("Web search error:")
                    && result != "No web search results found."
                    && let Ok(mut status) = progress_live_status.lock()
                {
                    let sources = parse_web_search_sources(&result);
                    status.web_sources.extend(sources);
                }
            }
            AgentProgress::ToolDiscovery { .. }
            | AgentProgress::DeviceState { .. }
            | AgentProgress::ToolProgress { .. }
            | AgentProgress::ToolArtifacts { .. }
            | AgentProgress::SubagentStarted { .. }
            | AgentProgress::SubagentFinished { .. }
            | AgentProgress::ExecutionUpdate { .. } => {}
            AgentProgress::PlanUpdated { plan } => {
                if let Ok(mut status) = progress_live_status.lock() {
                    status.thinking = None;
                    status.waiting_for_network = None;
                    let mut card = format!(
                        "{}┌─ Plan: {} {}\n",
                        crate::terminal_theme::ANSI_ACCENT_BOLD,
                        plan.objective,
                        crate::terminal_theme::ANSI_RESET
                    );
                    for task in &plan.tasks {
                        let mark = match task.status.as_str() {
                            "completed" => "\x1b[32m[✓]\x1b[0m",
                            "in_progress" => "\x1b[33m[>]\x1b[0m",
                            "failed" => "\x1b[31m[✗]\x1b[0m",
                            _ => "\x1b[90m[ ]\x1b[0m",
                        };
                        card.push_str(&format!("│  {} {}\n", mark, task.title));
                    }
                    card.push_str(&format!(
                        "{}└────────────────────────────────────────{}",
                        crate::terminal_theme::ANSI_ACCENT_BOLD,
                        crate::terminal_theme::ANSI_RESET
                    ));
                    status.tasks.push(card.into());
                    render_live_status(&mut status);
                }
            }
            AgentProgress::RunCompleted { summary } => {
                if let Ok(mut status) = progress_live_status.lock() {
                    status.thinking = None;
                    status.waiting_for_network = None;
                    commit_activity_snapshot(&mut status);

                    let lines = run_summary_lines(&summary);
                    insert_permanent_lines(&mut status, &lines);
                }
            }
        }
    };

    let chunk_tui = options.tui.clone();
    let on_chunk = move |delta: String| {
        if let Some(tui) = &chunk_tui {
            tui.append_assistant_delta(&delta);
        }
    };

    let user_name = MemoryStore::open_default()
        .ok()
        .and_then(|memory| memory.get_profile("name").ok().flatten());

    let target_chat_id = options.chat_id.as_deref().unwrap_or(CHAT_CLI_ID);

    let agent_loop = mint_core::with_turn_start_listener(
        target_chat_id.to_owned(),
        move |id| {
            if let Some(receipt) = &receipt
                && let Err(error) = receipt.bind(id)
            {
                eprintln!("Library reference: {error}")
            }
        },
        orchestrate_agent_loop(
            config,
            task,
            root,
            image_data_uri,
            None,
            video_data_uri,
            Some(target_chat_id),
            None,
            user_name.as_deref(),
            options.pinned_mcp_server.as_deref(),
            options.fast_mode,
            options.plan_mode,
            approve_cb,
            progress_cb,
            on_chunk,
        ),
    );
    let res = tokio::select! {
        res = agent_loop => res,
        _ = wait_for_escape_interrupt(Arc::clone(&approval_active), Arc::clone(&live_status)) => {
            Err(OrchestrationError::Agent("interrupted by user (Esc / Ctrl+C)".into()))
        }
        _ = tokio::signal::ctrl_c() => {
            Err(OrchestrationError::Agent("interrupted by Ctrl+C".into()))
        }
    };
    avatar_bridge.on_turn_end(res.is_ok());
    agent_done.store(true, Ordering::Relaxed);
    if !options.fast_mode
        && let Ok(mut status) = live_status.lock()
    {
        status.thinking = None;
        status.waiting_for_network = None;
        status.accepting_input = false;
        commit_activity_snapshot(&mut status);
        if let Ok(mut out) = queued_out.lock() {
            *out = options
                .tui
                .as_ref()
                .map(|tui| tui.take_queued())
                .unwrap_or_else(|| status.queued.clone());
        }
        if let Ok(mut out) = draft_out.lock() {
            *out = options
                .tui
                .as_ref()
                .and_then(|tui| tui.draft())
                .or_else(|| (!status.draft.is_empty()).then(|| status.draft.iter().collect()));
        }
        clear_live_status(&mut status);
    } else if let Some(tui) = options.tui.as_ref() {
        if let Ok(mut out) = queued_out.lock() {
            *out = tui.take_queued();
        }
        if let Ok(mut out) = draft_out.lock() {
            *out = tui.draft();
        }
    }
    let mut res = res.map_err(|e| anyhow!("{}", e))?;
    if let Ok(status) = live_status.lock() {
        if res.input_tokens == 0 && status.input_tokens > 0 {
            res.input_tokens = status.input_tokens;
        }
        if res.generated_tokens == 0 && status.generated_tokens > 0 {
            res.generated_tokens = status.generated_tokens;
        }
    }

    let badge_plain = if let Some(orig_provider) = &res.fallback {
        let reason_suffix = if let Some(reason) = &res.fallback_reason {
            format!(" ({reason})")
        } else {
            String::new()
        };
        format!(
            "{} • {}{} → fallback: {} • {}",
            orig_provider,
            crate::active_model(orig_provider, config),
            reason_suffix,
            res.provider,
            res.model
        )
    } else {
        format!("{} • {}", res.provider, res.model)
    };

    let (tw, _) = markdown::terminal_size_or_default();
    let width = (tw as usize).saturating_sub(6).max(40);
    let elapsed = format_elapsed(started_at.elapsed());
    let label_for = |cached: u64| {
        let tokens_suffix = format_worked_tokens(res.input_tokens, cached, res.generated_tokens);
        format!("─ Worked for {elapsed}{tokens_suffix} • {badge_plain}")
    };
    // Drop the cache detail rather than wrap the line in a narrow terminal.
    let mut label = label_for(res.cached_tokens);
    if strip_ansi_escapes(&label).chars().count() >= width {
        label = label_for(0);
    }
    let label_width = strip_ansi_escapes(&label).chars().count();
    let fill_len = width.saturating_sub(label_width + 1);
    let worked_line = format!("{DIM}{label} {}{RESET}", "─".repeat(fill_len));

    if let Some(tui) = &options.tui {
        let mut post_notices = Vec::new();
        if let Ok(mut status) = live_status.lock()
            && !status.web_sources.is_empty()
        {
            let sources = status.web_sources.drain(..).collect::<Vec<_>>();
            let text = format_tui_web_sources(&sources, MAX_TUI_WEB_SOURCES);
            if !text.is_empty() {
                post_notices.push(text);
            }
        }
        post_notices.push(worked_line);
        tui.begin_assistant_reveal(res.summary.clone(), post_notices);
        avatar_bridge.on_talking(false);
        return Ok(res);
    }

    let formatted_summary = format_markdown_bold(&sanitize_latex(&res.summary));
    print!("\n  {MINT}Mint:{RESET} ");
    avatar_bridge.on_talking(true);
    render_live_summary(&formatted_summary);
    avatar_bridge.on_talking(false);
    println!();

    // Print web search sources once after the streamed answer is complete.
    if let Ok(mut status) = live_status.lock()
        && !status.web_sources.is_empty()
    {
        println!("  {DIM}Sources:{RESET}");

        let mut domain_groups: Vec<(String, Vec<(String, String)>)> = Vec::new();
        for (title, url) in status.web_sources.drain(..) {
            let domain = extract_domain(&url);
            if let Some(group) = domain_groups.iter_mut().find(|(d, _)| d == &domain) {
                group.1.push((title, url));
            } else {
                domain_groups.push((domain, vec![(title, url)]));
            }
        }

        for (i, (domain, items)) in domain_groups.iter().enumerate() {
            let (first_title, first_url) = &items[0];
            let extra_count = items.len() - 1;
            if extra_count > 0 {
                println!(
                    "  {DIM}{}.{RESET} {BLUE}{}{RESET} {DIM}({}){RESET} {CYAN}[+{} extra]{RESET}",
                    i + 1,
                    first_title,
                    domain,
                    extra_count
                );
            } else {
                println!(
                    "  {DIM}{}.{RESET} {BLUE}{}{RESET} {DIM}({}){RESET}",
                    i + 1,
                    first_title,
                    domain
                );
            }
            println!("     {DIM}{}{RESET}", first_url);
        }
        println!();
    }

    println!("  {worked_line}");

    Ok(res)
}

#[cfg(test)]
mod save_plan_file_tests {
    use super::*;

    #[test]
    fn slugify_plan_title_uses_first_line_and_strips_markdown_bullet() {
        let plan = "# Add dark mode\n\nStep 1: ...";
        assert_eq!(slugify_plan_title(plan), "add-dark-mode");
    }

    #[test]
    fn slugify_plan_title_falls_back_when_first_line_has_no_ascii() {
        // An all-Thai first line has no ASCII alphanumerics to keep, so this
        // falls back to a fixed placeholder rather than an empty slug.
        assert_eq!(slugify_plan_title("แผนงานภาษาไทยล้วน"), "plan");
    }

    #[test]
    fn save_plan_file_writes_under_agents_plans_and_round_trips_content() {
        let root = std::env::temp_dir().join(format!(
            "mint-cli-save-plan-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();

        let plan = "# Ship the thing\n\n1. Do it\n2. Verify it";
        let path = save_plan_file(&root, plan).expect("save_plan_file should succeed");

        assert!(path.starts_with(root.join(".agents").join("plans")));
        assert!(path.to_string_lossy().ends_with("-ship-the-thing.md"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), plan);

        let _ = std::fs::remove_dir_all(&root);
    }
}

/// The `↑ input (cache n) · ↓ output` part of the turn footer. `cached` is
/// already counted inside `input`.
fn format_worked_tokens(input: u64, cached: u64, generated: u64) -> String {
    if input == 0 && generated == 0 {
        return String::new();
    }
    let cache = if cached > 0 {
        format!(" (cache {})", format_token_count_bare(cached))
    } else {
        String::new()
    };
    format!(
        " • ↑ {}{cache} · {RESET}↓ {}{DIM}",
        format_token_count_bare(input),
        format_token_count_bare(generated)
    )
}

#[cfg(test)]
mod worked_tokens_tests {
    use super::*;

    #[test]
    fn shows_cache_only_when_reported() {
        let line = strip_ansi_escapes(&format_worked_tokens(287_200, 251_000, 5_300));
        assert_eq!(line, " • ↑ 287.2k (cache 251.0k) · ↓ 5.3k");
        let line = strip_ansi_escapes(&format_worked_tokens(287_200, 0, 5_300));
        assert_eq!(line, " • ↑ 287.2k · ↓ 5.3k");
    }
}

#[cfg(test)]
mod format_markdown_bold_tests {
    use super::*;

    /// Strips ANSI escape sequences so a test can check for literal text without caring
    /// whether syntax highlighting split it into several differently-colored spans.
    fn strip_ansi(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' && chars.peek() == Some(&'[') {
                chars.next();
                for c2 in chars.by_ref() {
                    if c2.is_ascii_alphabetic() {
                        break;
                    }
                }
                continue;
            }
            out.push(c);
        }
        out
    }

    #[test]
    fn h1_header_marker_is_stripped_and_styled() {
        let out = format_markdown_bold("# Title");
        assert!(!out.contains('#'), "marker should be stripped: {out}");
        assert!(out.contains("Title"));
        assert!(out.contains("\x1b[4m"), "H1 should be underlined: {out}");
    }

    #[test]
    fn h1_and_h2_are_visually_distinct() {
        let h1 = format_markdown_bold("# One");
        let h2 = format_markdown_bold("## Two");
        assert_ne!(h1.replace("One", ""), h2.replace("Two", ""));
    }

    #[test]
    fn code_block_gets_borders_and_language_label() {
        let out = format_markdown_bold("```python\nprint(1)\n```");
        assert!(out.contains('┌'), "missing top border: {out}");
        assert!(out.contains('└'), "missing bottom border: {out}");
        assert!(out.contains("python"), "missing language label: {out}");
        assert!(
            strip_ansi(&out).contains("print(1)"),
            "code content dropped: {out}"
        );
        assert!(
            !out.contains('│'),
            "code block should not have vertical pipe gutter: {out}"
        );
        assert!(
            strip_ansi(&out).contains("  print(1)"),
            "code block should be indented with 2 spaces: {out}"
        );
    }

    #[test]
    fn code_comment_starting_with_hash_is_not_treated_as_a_header() {
        let out = format_markdown_bold("```\n# not a header\n```");
        assert!(
            strip_ansi(&out).contains("# not a header"),
            "code content mangled: {out}"
        );
    }

    #[test]
    fn known_language_gets_syntax_highlighted() {
        let out = format_markdown_bold("```python\nprint(1)\n```");
        // A recognized language should split the line into multiple differently-colored
        // ANSI spans rather than the single gutter-only color the fallback path uses.
        let color_codes = out.matches("\x1b[38;2;").count();
        assert!(
            color_codes > 2,
            "expected multiple highlight colors for a known language, got {color_codes}: {out}"
        );
    }

    #[test]
    fn unrecognized_language_falls_back_to_plain_code() {
        let out = format_markdown_bold("```not-a-real-language\nsome text\n```");
        assert!(
            strip_ansi(&out).contains("some text"),
            "code content dropped: {out}"
        );
    }

    #[test]
    fn fenceless_code_block_falls_back_to_plain_code() {
        let out = format_markdown_bold("```\nsome text\n```");
        assert!(
            strip_ansi(&out).contains("some text"),
            "code content dropped: {out}"
        );
    }
}

#[cfg(test)]
mod command_output_preview_tests {
    use super::*;

    #[test]
    fn caps_at_seven_lines_and_notes_the_rest() {
        let stdout: String = (1..=25)
            .map(|i| format!("line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let result =
            format!("exit: 0\nmode: readOnly\nsandboxed: false\nstdout:\n{stdout}\nstderr:\n");

        let preview = command_output_preview(&result);

        assert_eq!(
            preview.len(),
            8,
            "7 lines + 1 truncation-note line: {preview:?}"
        );
        assert_eq!(preview[0], "exit: 0");
        assert_eq!(preview[6], "line 5");
        assert_eq!(preview[7], "... 21 more lines");
    }

    #[test]
    fn a_single_very_long_line_is_cut_down_too() {
        let long_line = "x".repeat(400);
        let result = format!("exit: 0\nstdout:\n{long_line}\nstderr:\n");

        let preview = command_output_preview(&result);

        let content_line = &preview[2];
        assert!(
            content_line.chars().count() <= 121,
            "expected the long line truncated to ~120 chars, got {} chars",
            content_line.chars().count()
        );
        assert!(content_line.ends_with('…'));
    }

    #[test]
    fn short_output_is_left_untouched() {
        let result = "exit: 0\nstdout:\nhello\nstderr:\n";
        assert_eq!(
            command_output_preview(result),
            vec!["exit: 0", "stdout:", "hello", "stderr:"]
        );
    }
}

#[cfg(test)]
mod skill_card_tests {
    use super::*;

    #[test]
    fn skill_labels_distinguish_full_load_failure_and_preview() {
        assert_eq!(
            skill_read_label("review", "[Loaded skill: review]\nbody"),
            "Loaded skill: review"
        );
        assert_eq!(
            skill_read_label("review", "Error: denied"),
            "Failed to read skill: review"
        );
        assert_eq!(
            skill_read_label("review", "Blocked by hook: denied"),
            "Failed to read skill: review"
        );
        assert_eq!(
            skill_read_label("review", "1 | header"),
            "Read skill preview: review"
        );
    }

    #[test]
    fn recognizes_workspace_skill_paths() {
        assert_eq!(
            skill_name_for_read_path("/repo/.agents/skills/daily-report/SKILL.md"),
            Some("daily-report".to_string())
        );
        assert_eq!(
            skill_name_for_read_path("/repo/skills/refactor-helper/skill.md"),
            Some("refactor-helper".to_string())
        );
    }

    #[test]
    fn recognizes_global_flat_skill_files() {
        assert_eq!(
            skill_name_for_read_path("/home/user/.config/mint/mint-skills/notes.md"),
            Some("notes".to_string())
        );
    }

    #[test]
    fn recognizes_global_skill_subdirectories_too() {
        assert_eq!(
            skill_name_for_read_path("/home/user/.config/mint/mint-skills/daily-report/SKILL.md"),
            Some("daily-report".to_string())
        );
    }

    #[test]
    fn an_ordinary_file_read_is_not_mistaken_for_a_skill() {
        assert_eq!(
            skill_name_for_read_path("/repo/src/main.rs"),
            None,
            "a plain source file must never render as a Skill(...) card"
        );
        assert_eq!(skill_name_for_read_path("/repo/README.md"), None);
    }

    #[test]
    fn parses_skill_names_out_of_a_memory_recall_result() {
        let result =
            "[Skill: daily-report]\nSome content here\n\n[Skill: refactor-helper]\nMore content";
        assert_eq!(
            skill_names_from_memory_recall(result),
            vec!["daily-report", "refactor-helper"]
        );
    }

    #[test]
    fn memory_recall_result_with_no_skill_hits_yields_nothing() {
        let result = "[2026-08-01] You: hi\nMint: hello";
        assert!(skill_names_from_memory_recall(result).is_empty());
    }

    #[test]
    fn execution_update_progress_notes_highlight_succeeded_and_failed() {
        use mint_core::{ExecutionEvidence, ExecutionState};
        let update = AgentProgress::ExecutionUpdate {
            call_id: "test".into(),
            executions: vec![
                ExecutionEvidence {
                    call_id: "test1".into(),
                    command: "ls -la".into(),
                    state: ExecutionState::Succeeded,
                    exit_code: Some(0),
                    job_id: None,
                    revision: 1,
                    check: false,
                    condition_verified: None,
                },
                ExecutionEvidence {
                    call_id: "test2".into(),
                    command: "cargo check".into(),
                    state: ExecutionState::Failed,
                    exit_code: Some(1),
                    job_id: None,
                    revision: 2,
                    check: true,
                    condition_verified: None,
                },
            ],
        };
        let notes = mcp_progress_notes(&update).expect("should produce notes");
        assert_eq!(notes.len(), 2);
        assert!(notes[0].contains("[Command]"));
        assert!(notes[0].contains("Succeeded"));
        assert!(notes[0].contains("exit 0"));
        assert!(notes[1].contains("[Check]"));
        assert!(notes[1].contains("Failed"));
        assert!(notes[1].contains("exit 1"));
    }

    #[test]
    fn format_tui_web_sources_handles_empty_under_limit_and_over_limit() {
        assert_eq!(format_tui_web_sources(&[], 5), "");

        let three_items = vec![
            ("Site 1".into(), "https://example.com/1".into()),
            ("Site 2".into(), "https://example.com/2".into()),
            ("Site 3".into(), "https://example.com/3".into()),
        ];
        let out = format_tui_web_sources(&three_items, 5);
        assert!(out.starts_with("Sources:\n"));
        assert!(out.contains("1. Site 1\n   https://example.com/1"));
        assert!(out.contains("2. Site 2\n   https://example.com/2"));
        assert!(out.contains("3. Site 3\n   https://example.com/3"));
        assert!(!out.contains("more sources"));
        assert!(!out.contains("Ctrl+O details"));

        let eight_items: Vec<_> = (1..=8)
            .map(|i| (format!("Site {i}"), format!("https://example.com/{i}")))
            .collect();
        let out = format_tui_web_sources(&eight_items, 5);
        assert!(out.contains("1. Site 1\n   https://example.com/1"));
        assert!(out.contains("5. Site 5\n   https://example.com/5"));
        assert!(!out.contains("6. Site 6"));
        assert!(out.contains("… [+3 more sources] · "));
        assert!(out.contains("Ctrl+O view web_search"));
        assert!(out.contains(crate::terminal_theme::ANSI_MUTED));
        assert!(out.contains(crate::terminal_theme::ANSI_BLUE));
    }
}
