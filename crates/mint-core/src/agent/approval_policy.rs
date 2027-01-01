//! Decides which approvals need a person.
//!
//! A surface whose user is present (terminal, Desktop, Web) runs its turn inside
//! [`scope`]. The agent loop then asks [`ApprovalPolicy::decide`] before showing a
//! prompt, for Mint's own tools and for the ones Claude CLI and Codex CLI forward.
//! Bridges, cron and worktree tasks stay outside the scope and keep their own,
//! stricter rules.
//!
//! In order: a `Deny` rule refuses, a destructive command asks, then a command runs
//! without asking when every part of it is read-only, remembered, or within the
//! chosen [`ApprovalMode`]. Whatever cannot be understood is asked about.

mod commands;
mod shell;

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    AgentApproval, ApprovalOutcome, MintConfig, PermissionDecision, PermissionRule, SafetyTier,
};
use commands::{Level, Walk, Workspace};

/// Answers a surface sends back for the two "don't ask again" choices.
pub const REMEMBER_SESSION: &str = "__remember_session__";
pub const REMEMBER_PROJECT: &str = "__remember_project__";

/// What the policy itself answers when a command may run, but only confined. Any
/// caller that does not know it treats it as "not approved".
pub const RUN_SANDBOXED: &str = "__run_sandboxed__";
/// Added to the mode of a command the agent wants to run outside the sandbox.
pub(crate) const OUTSIDE_SANDBOX: &str = "outside the sandbox";

/// Config keys, kept in `MintConfig::extra` beside the other UI preferences.
pub const MODE_KEY: &str = "approvalMode";
pub const SANDBOX_KEY: &str = "sandboxAutoAllow";

/// Rule tools that exist only here.
const WORKSPACE_EDITS: &str = "workspace_edits";
const CLAUDE_TOOL: &str = "claude_tool";

const MAX_REMEMBERED: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ApprovalMode {
    /// Only read-only and remembered actions run without asking.
    #[default]
    Ask,
    /// Also edits files inside the workspace.
    AcceptEdits,
    /// Also runs everyday project commands the risk check knows.
    Auto,
}

impl ApprovalMode {
    pub const ALL: [Self; 3] = [Self::Ask, Self::AcceptEdits, Self::Auto];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AcceptEdits => "acceptEdits",
            Self::Auto => "auto",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask first",
            Self::AcceptEdits => "Accept edits",
            Self::Auto => "Auto",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Ask => "Asks before every change; read-only commands just run",
            Self::AcceptEdits => "Edits files in the workspace without asking",
            Self::Auto => "Also builds, tests and commits; asks about anything risky",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text
            .trim()
            .to_ascii_lowercase()
            .replace(['-', '_', ' '], "")
            .as_str()
        {
            "ask" | "default" | "manual" => Some(Self::Ask),
            "acceptedits" | "edits" | "edit" => Some(Self::AcceptEdits),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    /// Anything unknown in the file means the strictest mode.
    pub fn from_config(config: &MintConfig) -> Self {
        config
            .extra
            .get(MODE_KEY)
            .and_then(Value::as_str)
            .and_then(Self::parse)
            .unwrap_or_default()
    }

    fn level(self) -> Level {
        match self {
            Self::Ask => Level::Read,
            Self::AcceptEdits => Level::Edit,
            Self::Auto => Level::Auto,
        }
    }
}

pub fn sandbox_auto_allow(config: &MintConfig) -> bool {
    config.extra.get(SANDBOX_KEY).and_then(Value::as_bool) == Some(true)
}

/// What the "don't ask again" choices would cover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remember {
    /// Shown to the user, e.g. `npm test *`.
    pub label: String,
    /// Whether it can also be saved for this project.
    pub project: bool,
    #[serde(skip)]
    rules: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Deny,
    /// Run it, but only inside the restricted sandbox.
    Sandbox,
    Ask,
}

type SessionKey = (String, PathBuf);

/// Remembered until Mint closes, per chat and workspace.
static SESSION_RULES: LazyLock<Mutex<HashMap<SessionKey, Vec<PermissionRule>>>> =
    LazyLock::new(Default::default);

tokio::task_local! {
    static POLICY: ApprovalPolicy;
}

#[derive(Debug, Clone)]
pub struct ApprovalPolicy {
    config: MintConfig,
    root: PathBuf,
    chat_id: String,
}

/// Runs a turn whose user is present, so routine approvals can be skipped.
pub async fn scope<F: Future>(policy: ApprovalPolicy, turn: F) -> F::Output {
    POLICY.scope(policy, turn).await
}

pub(crate) fn current() -> Option<ApprovalPolicy> {
    POLICY.try_with(Clone::clone).ok()
}

impl ApprovalPolicy {
    pub fn new(config: &MintConfig, root: &Path, chat_id: &str) -> Self {
        Self {
            config: config.clone(),
            root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
            chat_id: chat_id.to_owned(),
        }
    }

    fn key(&self) -> SessionKey {
        (self.chat_id.clone(), self.root.clone())
    }

    fn rules(&self) -> Vec<PermissionRule> {
        let mut rules = self.config.permission_rules.clone();
        let session = SESSION_RULES.lock().unwrap_or_else(|e| e.into_inner());
        rules.extend(session.get(&self.key()).into_iter().flatten().cloned());
        rules
    }

    fn level(&self, rules: &[PermissionRule]) -> Level {
        let level = ApprovalMode::from_config(&self.config).level();
        if rules.iter().any(|rule| rule.tool == WORKSPACE_EDITS) {
            level.max(Level::Edit)
        } else {
            level
        }
    }

    pub fn decide(&self, approval: &AgentApproval) -> Verdict {
        let rules = self.rules();
        let saved = |tool: &str, subject: &str| {
            crate::permission_decision_for(&rules, tool, subject, &self.root)
        };
        let from_rule = |decision: Option<PermissionDecision>| match decision {
            Some(PermissionDecision::Allow) => Verdict::Allow,
            Some(PermissionDecision::Deny) => Verdict::Deny,
            None => Verdict::Ask,
        };
        match approval {
            AgentApproval::RunShell {
                command,
                mode,
                background,
            } => self.decide_shell(&rules, command, mode, *background),
            AgentApproval::WriteFile { path, .. } => {
                self.decide_edit(&rules, path, saved("write_file", path))
            }
            AgentApproval::ApplyPatch { path, .. } => {
                self.decide_edit(&rules, path, saved("apply_patch", path))
            }
            AgentApproval::NoteWrite { path, .. } => {
                self.decide_edit(&rules, path, saved("note_write", path))
            }
            AgentApproval::UserApproval { .. } => match claude_tool(approval) {
                Some(subject) => from_rule(saved(CLAUDE_TOOL, &subject)),
                None => Verdict::Ask,
            },
            // MCP tools have their own allow list, applied where they are called,
            // and Claude's are matched against it here.
            AgentApproval::McpTool { server, tool, .. }
                if crate::mcp::is_mcp_tool_allowed(&self.config, server, tool) =>
            {
                Verdict::Allow
            }
            _ => Verdict::Ask,
        }
    }

    fn decide_edit(
        &self,
        rules: &[PermissionRule],
        path: &str,
        saved: Option<PermissionDecision>,
    ) -> Verdict {
        match saved {
            Some(PermissionDecision::Deny) => Verdict::Deny,
            Some(PermissionDecision::Allow) => Verdict::Allow,
            None if self.level(rules) >= Level::Edit
                && Workspace::new(&self.root, Some(&self.config)).writable(&self.root, path) =>
            {
                Verdict::Allow
            }
            None => Verdict::Ask,
        }
    }

    fn decide_shell(
        &self,
        rules: &[PermissionRule],
        command: &str,
        mode: &str,
        background: bool,
    ) -> Verdict {
        match rule_decision(rules, command, &self.root, self.level(rules)) {
            Some(PermissionDecision::Deny) => return Verdict::Deny,
            Some(PermissionDecision::Allow) if !is_blocked(command) => return Verdict::Allow,
            _ => {}
        }
        if is_blocked(command) {
            return Verdict::Ask;
        }
        let parts = parse(command);
        if let Some(parts) = &parts {
            let level = self.level(rules);
            let workspace = Workspace::new(&self.root, Some(&self.config));
            let mut walk = Walk::new(&workspace);
            let covered = parts.iter().all(|part| {
                if walk.allows(part, level) {
                    return true;
                }
                let remembered =
                    walk.surroundings_ok(part, level) && allowed_by_rule(rules, part, &self.root);
                if remembered {
                    walk.follow(part);
                }
                remembered
            });
            if covered {
                return Verdict::Allow;
            }
        }
        // Provider CLIs run their own commands, so only they can confine them.
        let own = !matches!(mode, "Claude CLI" | "Codex CLI") && !mode.contains(OUTSIDE_SANDBOX);
        let worth_trying = parts.is_none_or(|parts| {
            !parts
                .iter()
                .any(|part| commands::always_asks(part) || commands::needs_network(part))
        }) && !shell::rough_segments(command)
            .iter()
            .any(|words| rough_always_asks(words));
        if own
            && !background
            && worth_trying
            && sandbox_auto_allow(&self.config)
            && crate::shell::restricted_sandbox_available(&self.config, &self.root)
        {
            return Verdict::Sandbox;
        }
        Verdict::Ask
    }

    /// Turns a surface's "don't ask again" answer into a rule. `None` when the
    /// answer is something else, such as feedback for the agent.
    pub(crate) fn remember(
        &self,
        approval: &AgentApproval,
        outcome: &ApprovalOutcome,
    ) -> Option<Result<ApprovalOutcome, String>> {
        let ApprovalOutcome::Intercepted(answer) = outcome else {
            return None;
        };
        let project = match answer.as_str() {
            REMEMBER_SESSION => false,
            REMEMBER_PROJECT => true,
            _ => return None,
        };
        // Work the rule out again here: the surface only says "yes, that one".
        let Some(remember) = remember_option(approval, &self.root) else {
            return Some(Ok(ApprovalOutcome::Denied));
        };
        let rules: Vec<_> = remember
            .rules
            .into_iter()
            .map(|(tool, pattern)| PermissionRule {
                tool,
                pattern,
                decision: PermissionDecision::Allow,
                project_root: Some(self.root.clone()),
            })
            .collect();
        if project && remember.project {
            let saved = crate::load_config()
                .map_err(|error| error.to_string())
                .and_then(|mut config| {
                    for rule in &rules {
                        if !config.permission_rules.contains(rule) {
                            config.permission_rules.push(rule.clone());
                        }
                    }
                    crate::save_config(&config).map_err(|error| error.to_string())
                });
            // The user did approve this run; it is only remembered for less long.
            if let Err(error) = saved {
                eprintln!("Mint could not save the approval rule: {error}");
            }
        }
        let mut session = SESSION_RULES.lock().unwrap_or_else(|e| e.into_inner());
        let remembered = session.entry(self.key()).or_default();
        for rule in rules {
            if !remembered.contains(&rule) {
                remembered.push(rule);
            }
        }
        Some(Ok(ApprovalOutcome::Approved))
    }

    /// Settings that let Claude CLI confine its own commands and run them without
    /// asking. Destructive ones still come to Mint, and so does anything that
    /// has to leave the sandbox.
    pub(crate) fn claude_sandbox_settings(&self) -> Option<Value> {
        if !sandbox_auto_allow(&self.config) {
            return None;
        }
        let rules = self.rules();
        let deny: Vec<_> = rules
            .iter()
            .filter(|rule| {
                rule.tool == "run_shell"
                    && rule.decision == PermissionDecision::Deny
                    && rule
                        .project_root
                        .as_deref()
                        .is_none_or(|root| root == self.root)
            })
            .map(|rule| format!("Bash({})", rule.pattern))
            .collect();
        let ask: Vec<_> = CLAUDE_SANDBOX_ASKS
            .iter()
            .map(|command| format!("Bash({command} *)"))
            .collect();
        Some(json!({
            "sandbox": {
                "enabled": true,
                "autoAllowBashIfSandboxed": true,
                // The sandbox puts placeholder files in the workspace that git would
                // report, so git runs outside it and is decided here instead.
                "excludedCommands": ["git *"],
            },
            "permissions": { "ask": ask, "deny": deny },
        }))
    }
}

/// Asks through the policy first, and only then through the surface.
pub fn answer(
    policy: Option<&ApprovalPolicy>,
    approval: &AgentApproval,
    ask: impl FnOnce(&AgentApproval) -> Result<ApprovalOutcome, String>,
) -> Result<ApprovalOutcome, String> {
    let Some(policy) = policy else {
        return ask(approval);
    };
    match policy.decide(approval) {
        Verdict::Allow => return Ok(ApprovalOutcome::Approved),
        Verdict::Deny => return Ok(ApprovalOutcome::Denied),
        Verdict::Sandbox => return Ok(ApprovalOutcome::Intercepted(RUN_SANDBOXED.into())),
        Verdict::Ask => {}
    }
    let outcome = ask(approval)?;
    policy.remember(approval, &outcome).unwrap_or(Ok(outcome))
}

/// Whether the agent's `verify` step may run `command` on its own: reading and
/// everyday checks, nothing else.
pub(crate) fn is_routine_check(command: &str, root: &Path) -> bool {
    let workspace = Workspace::new(root, None);
    let mut walk = Walk::new(&workspace);
    !is_blocked(command)
        && parse(command)
            .is_some_and(|parts| parts.iter().all(|part| walk.allows(part, Level::Auto)))
}

/// Destructive even inside the workspace, where a sandbox does not help.
const CLAUDE_SANDBOX_ASKS: &[&str] = &[
    "rm",
    "rmdir",
    "shred",
    "unlink",
    "truncate",
    "dd",
    "sudo",
    "chmod",
    "chown",
    "kill",
    "pkill",
    "killall",
    "git push",
    "git reset",
    "git clean",
    "git checkout",
    "git restore",
    "git switch",
    "git rebase",
    "git stash",
    "git branch",
    "git tag",
    "git merge",
    "npm publish",
    "cargo publish",
    "gh",
    "ssh",
    "docker",
];

fn rough_always_asks(words: &[String]) -> bool {
    let line = words.join(" ");
    CLAUDE_SANDBOX_ASKS
        .iter()
        .any(|command| line == *command || line.starts_with(&format!("{command} ")))
}

/// Windows shells split and quote differently, so nothing is read off a command
/// there and only exact rules apply.
fn parse(command: &str) -> Option<Vec<shell::Part>> {
    if cfg!(windows) {
        return None;
    }
    shell::parse(command)
}

fn is_blocked(command: &str) -> bool {
    crate::classify_shell_command(command).tier == SafetyTier::Blocked
}

/// `npm test *` covers `npm test` and `npm test -- --run`, but not `npm testing`.
fn pattern_matches(pattern: &str, words: &[&str]) -> bool {
    if let Some(prefix) = pattern.strip_suffix(" *")
        && !prefix.contains('*')
    {
        let prefix: Vec<_> = prefix.split_whitespace().collect();
        return !prefix.is_empty() && words.starts_with(&prefix);
    }
    crate::config::glob_match(pattern, &words.join(" "))
}

fn allowed_by_rule(rules: &[PermissionRule], part: &shell::Part, root: &Path) -> bool {
    if part
        .words
        .first()
        .is_none_or(|program| program.dynamic || program.glob)
    {
        return false;
    }
    let words: Vec<_> = part.words.iter().map(|word| word.text.as_str()).collect();
    rules.iter().any(|rule| {
        rule.tool == "run_shell"
            && rule.decision == PermissionDecision::Allow
            && in_project(rule, root)
            && pattern_matches(&rule.pattern, &words)
    })
}

fn in_project(rule: &PermissionRule, root: &Path) -> bool {
    rule.project_root.as_deref().is_none_or(|at| at == root)
}

/// The saved decision for a whole command line: `Deny` if any part of it is
/// denied, `Allow` only if every part of it is allowed.
pub(crate) fn shell_rule_decision(
    rules: &[PermissionRule],
    command: &str,
    root: &Path,
) -> Option<PermissionDecision> {
    rule_decision(rules, command, root, Level::Edit)
}

fn rule_decision(
    rules: &[PermissionRule],
    command: &str,
    root: &Path,
    level: Level,
) -> Option<PermissionDecision> {
    let of = |decision: PermissionDecision| {
        rules.iter().filter(move |rule| {
            rule.tool == "run_shell" && rule.decision == decision && in_project(rule, root)
        })
    };
    let parts = parse(command);
    if of(PermissionDecision::Deny).next().is_some() {
        let mut lines = shell::rough_segments(command);
        lines.extend(
            parts
                .iter()
                .flatten()
                .map(|part| part.words.iter().map(|word| word.text.clone()).collect()),
        );
        let denied = of(PermissionDecision::Deny).any(|rule| {
            crate::config::glob_match(&rule.pattern, command)
                || lines.iter().any(|words| {
                    let words: Vec<_> = words.iter().map(String::as_str).collect();
                    pattern_matches(&rule.pattern, &words)
                })
        });
        if denied {
            return Some(PermissionDecision::Deny);
        }
    }
    // Rules that name the whole command, or deliberately everything.
    if of(PermissionDecision::Allow)
        .any(|rule| rule.pattern == "*" || (rule.pattern == command && !command.contains('*')))
    {
        return Some(PermissionDecision::Allow);
    }
    let workspace = Workspace::new(root, None);
    let walk = Walk::new(&workspace);
    parts
        .is_some_and(|parts| {
            parts
                .iter()
                .all(|part| walk.surroundings_ok(part, level) && allowed_by_rule(rules, part, root))
        })
        .then_some(PermissionDecision::Allow)
}

/// What a surface may offer to stop asking about, or `None` when this action
/// has to be decided every time.
pub fn remember_option(approval: &AgentApproval, root: &Path) -> Option<Remember> {
    match approval {
        AgentApproval::RunShell { command, .. } => remember_shell(command, root).ok(),
        AgentApproval::WriteFile { path, .. }
        | AgentApproval::ApplyPatch { path, .. }
        | AgentApproval::NoteWrite { path, .. } => {
            let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
            Workspace::new(&root, None)
                .writable(&root, path)
                .then(|| Remember {
                    label: "all file edits in this workspace".into(),
                    project: false,
                    rules: vec![(WORKSPACE_EDITS.into(), "*".into())],
                })
        }
        AgentApproval::UserApproval { .. } => {
            let subject = claude_tool(approval)?;
            Some(Remember {
                label: subject.clone(),
                project: true,
                rules: vec![(CLAUDE_TOOL.into(), subject)],
            })
        }
        _ => None,
    }
}

/// Why [`remember_option`] has nothing to offer for a command or an edit, to
/// follow "can't be remembered:". `None` when there is an offer, or when this
/// kind of action never has one.
pub fn ask_reason(approval: &AgentApproval, root: &Path) -> Option<String> {
    match approval {
        AgentApproval::RunShell { command, .. } => remember_shell(command, root).err(),
        AgentApproval::WriteFile { .. }
        | AgentApproval::ApplyPatch { .. }
        | AgentApproval::NoteWrite { .. } => remember_option(approval, root)
            .is_none()
            .then(|| "this file is protected or outside the project".into()),
        _ => None,
    }
}

fn remember_shell(command: &str, root: &Path) -> Result<Remember, String> {
    if is_blocked(command) {
        return Err("it can be destructive".into());
    }
    let parts = parse(command).ok_or("Mint can't read all of this command")?;
    let workspace = Workspace::new(root, None);
    let mut walk = Walk::new(&workspace);
    let mut patterns: Vec<String> = Vec::new();
    for part in &parts {
        if walk.allows(part, Level::Read) {
            continue;
        }
        // Offering a pattern that would still ask next time is no help.
        if commands::always_asks(part) {
            return Err(format!("{} always asks", commands::name(part)));
        }
        if !walk.surroundings_ok(part, Level::Read) {
            return Err("it writes a file, sets a variable or changes folder".into());
        }
        walk.follow(part);
        let pattern = commands::pattern_for(part)
            .ok_or_else(|| format!("{} could do too much", commands::name(part)))?;
        if !patterns.contains(&pattern) {
            patterns.push(pattern);
        }
    }
    if patterns.is_empty() {
        return Err("it reads files that always ask".into());
    }
    if patterns.len() > MAX_REMEMBERED {
        return Err("it runs too many different programs".into());
    }
    Ok(Remember {
        label: patterns.join(", "),
        project: true,
        rules: patterns
            .into_iter()
            .map(|p| ("run_shell".into(), p))
            .collect(),
    })
}

/// Claude's web tools, named so a site is remembered on its own.
fn claude_tool(approval: &AgentApproval) -> Option<String> {
    let AgentApproval::UserApproval { title, prompt } = approval else {
        return None;
    };
    match title
        .strip_prefix("Allow Claude CLI to use ")?
        .strip_suffix('?')?
    {
        "WebSearch" => Some("WebSearch".into()),
        "WebFetch" => {
            let input: Value = serde_json::from_str(prompt).ok()?;
            let url = reqwest::Url::parse(input.get("url")?.as_str()?).ok()?;
            Some(format!("WebFetch {}", url.host_str()?))
        }
        _ => None,
    }
}

/// Settings pages send back the whole configuration they loaded earlier, which
/// would undo any rule saved since. They never edit rules, so keep the file's.
pub fn keep_saved_rules(config: &mut MintConfig) {
    if let Ok(saved) = crate::load_config() {
        config.permission_rules = saved.permission_rules;
    }
}

/// Picks up what was remembered or chosen since a long-lived session loaded its
/// configuration, so that saving it again undoes none of it.
pub fn refresh(config: &mut MintConfig) {
    let Ok(mut saved) = crate::load_config() else {
        return;
    };
    config.permission_rules = saved.permission_rules;
    for key in [MODE_KEY, SANDBOX_KEY] {
        match saved.extra.remove(key) {
            Some(value) => config.extra.insert(key.into(), value),
            None => config.extra.remove(key),
        };
    }
}

/// Saves only the mode, leaving the rest of the file as it is.
pub fn save_mode(mode: ApprovalMode) -> Result<(), String> {
    let mut config = crate::load_config().map_err(|error| error.to_string())?;
    config.extra.insert(MODE_KEY.into(), mode.as_str().into());
    crate::save_config(&config).map_err(|error| error.to_string())
}

/// Drops a rule removed from the settings from every open chat as well.
pub fn forget(rule: &PermissionRule) {
    let mut session = SESSION_RULES.lock().unwrap_or_else(|e| e.into_inner());
    for rules in session.values_mut() {
        rules.retain(|remembered| remembered != rule);
    }
}
