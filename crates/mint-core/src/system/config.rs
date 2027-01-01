use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("unable to determine the user config directory")]
    ConfigDirectoryUnavailable,
    #[error("unable to create config directory {path}: {source}")]
    CreateDirectory {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("unable to read config file {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("unable to parse config file {path}: {source}")]
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("unable to serialize config: {0}")]
    Serialize(serde_json::Error),
    #[error("unable to write config file {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

fn missing_tui_theme() -> String {
    String::new()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct MintConfig {
    pub theme: String,
    #[serde(default = "missing_tui_theme")]
    pub tui_theme: String,
    pub accent_color: String,
    pub language: String,
    pub assistant_mode: String,
    pub ai_provider: String,
    pub api_key: String,
    pub gemini_model: String,
    /// Authentication method for Google Gemini: `"api_key"` | `"oauth"` | `"cli"`.
    #[serde(default = "default_auth_method")]
    pub gemini_auth_method: String,
    pub anthropic_api_key: String,
    pub anthropic_model: String,
    /// Authentication method for Anthropic Claude: `"api_key"` | `"cli"`.
    #[serde(default = "default_auth_method")]
    pub anthropic_auth_method: String,
    pub openai_api_key: String,
    pub openai_model: String,
    /// Authentication method for OpenAI: `"api_key"` | `"oauth"` | `"cli"`.
    #[serde(default = "default_auth_method")]
    pub openai_auth_method: String,
    /// API key for OpenCode Zen (`OPENCODE_API_KEY`, used when `opencode_auth_method == "api_key"`).
    #[serde(default)]
    pub opencode_api_key: String,
    /// Model selected for OpenCode (`provider/model` in CLI mode, or bare Zen model ID in API Key mode).
    #[serde(default)]
    pub opencode_model: String,
    /// Authentication method for OpenCode: `"cli"` (default) | `"api_key"` (OpenCode Zen).
    #[serde(default = "default_opencode_auth_method")]
    pub opencode_auth_method: String,
    pub openrouter_api_key: String,
    pub openrouter_model: String,
    /// Context window of the selected OpenRouter model, in tokens. OpenRouter
    /// proxies models from ~4K to ~2M and the OpenAI chat API has no per-request
    /// window parameter, so this is a planning value only (used by
    /// `context_window_tokens` to time compaction) — set it to match the model
    /// you picked. Overshooting OpenRouter's real limit is a visible request
    /// error, not silent truncation.
    pub openrouter_num_ctx: usize,
    pub deepseek_api_key: String,
    pub deepseek_model: String,
    pub hf_api_key: String,
    pub hf_model: String,
    pub local_api_base_url: String,
    pub local_model_name: String,
    /// Context window your local OpenAI-compatible server (LM Studio, llama.cpp,
    /// vLLM, …) loaded the model with, in tokens. The OpenAI chat API can't set
    /// this per request, so Mint only uses it to time compaction — match it to
    /// the value you loaded, since some servers (e.g. LM Studio's default
    /// rolling-window policy) silently drop older tokens past it.
    pub local_openai_num_ctx: usize,
    pub ollama_host: String,
    pub ollama_model: String,
    /// Context window (`num_ctx`) Mint asks Ollama to allocate for its requests.
    /// Ollama's own default is tiny (~4K) and it silently truncates anything
    /// longer, so Mint sends this explicitly on every call and treats it as the
    /// real window (`context_window_tokens`). Raise it to match your model and
    /// hardware — the KV cache for a large window costs real RAM/VRAM.
    pub ollama_num_ctx: usize,
    pub nanobanana_model: String,
    /// Sampling temperature for AI completions. When `None`, Mint uses a smart
    /// model-aware default (0.6 for DeepSeek to prevent loops, 0.2 for coding on other models).
    #[serde(default)]
    pub temperature: Option<f64>,
    /// Optional per-model temperature overrides, keyed by model id (e.g. "deepseek-chat" => 0.65).
    #[serde(default)]
    pub model_temperatures: std::collections::HashMap<String, f64>,
    /// Whether thinking / reasoning is globally enabled by default.
    #[serde(default = "default_true")]
    pub thinking_enabled: bool,
    /// Default thinking effort: "low" | "medium" | "high" | "extra_high".
    #[serde(default = "default_thinking_effort")]
    pub thinking_effort: String,
    /// Per-model thinking configuration overrides, keyed by model id.
    #[serde(default)]
    pub model_thinking_configs: std::collections::HashMap<String, ModelThinkingConfig>,
    /// Active image-generation provider: "auto" | "nanobanana" | "dalle" | "stability" | "ideogram" | "replicate" | "bfl" | "agy"
    pub image_gen_provider: String,
    pub dalle_model: String,
    pub stability_api_key: String,
    pub stability_model: String,
    pub ideogram_api_key: String,
    pub ideogram_model: String,
    pub replicate_api_key: String,
    pub replicate_model: String,
    pub bfl_api_key: String,
    pub bfl_model: String,
    pub show_desktop_widget: bool,
    pub safety_enabled: bool,
    pub sandbox_mode: String,
    pub sandbox_command: String,
    /// Which backend implements shell sandboxing for `run_shell_command`:
    /// `"os"` (default) keeps the existing bwrap/sandbox-exec behavior;
    /// `"docker"` runs a `dispatch_subagent` subagent's shell commands inside
    /// a per-session container instead (see `system::docker_sandbox`). Only
    /// takes effect for calls that carry a `chat_id` — i.e. subagent
    /// sessions — never for the top-level agent loop. A subagent definition's
    /// own `sandbox:` frontmatter field overrides this per subagent.
    pub sandbox_backend: String,
    /// Docker image used to start a subagent's sandbox container when the
    /// resolved backend is `"docker"`. Must already exist locally or be
    /// pullable by the configured `docker` CLI.
    pub docker_sandbox_image: String,
    pub allowed_read_paths: Vec<PathBuf>,
    pub allowed_write_paths: Vec<PathBuf>,
    pub blocked_paths: Vec<PathBuf>,
    pub blocked_file_names: Vec<String>,
    pub disabled_tools: Vec<String>,
    pub agents: Vec<AgentConfig>,
    pub enable_agent_collaboration: bool,
    /// Maximum number of sub-agents run concurrently within a swarm batch
    /// (1..=8, default 4). Clamped when used.
    #[serde(default = "default_swarm_max_parallel")]
    pub swarm_max_parallel: usize,
    /// Maximum steps allowed per agent turn (default 40, clamped to 10..=200).
    #[serde(default = "default_agent_max_steps")]
    pub agent_max_steps: usize,
    /// When true, reflection after a reusable task proposes a new or refined
    /// workspace skill. Every proposal needs interactive approval before saving.
    /// Off by default; `/autoskill on` enables proposals, not unattended writes.
    pub auto_skill_writing: bool,
    /// When true, each turn runs a full-text search over the current
    /// conversation's older messages and injects the few most relevant to the
    /// user's message into the prompt (on top of the always-included recent
    /// window). On by default; `/autorecall off` or the Settings toggle disables
    /// it. See [`crate::orchestration::render_recalled_messages`].
    pub memory_recall: bool,
    /// When true, a background LLM pass after each turn that looks like it
    /// carries something worth remembering (`looks_fact_worthy`) extracts durable
    /// facts/preferences the user stated and writes them into the long-term
    /// `facts` table, so they ride every future turn. On by default (`/autofacts
    /// off` disables it): it costs an extra LLM call on
    /// each qualifying turn, without interactive approval — that's the
    /// self-evolving-memory behavior it exists for. See
    /// [`crate::orchestration::spawn_auto_memory_update`].
    pub auto_fact_extraction: bool,
    /// Legacy flag kept for backwards config compatibility; fact recall is now
    /// backed by the Markdown LLM Wiki (`WikiStore`).
    pub semantic_fact_recall: bool,
    /// Optional custom path to the LLM Wiki directory (e.g., an Obsidian vault).
    /// When `None` or blank, defaults to `<mint_config_dir>/wiki`.
    #[serde(default)]
    pub wiki_path: Option<String>,
    /// Number of pending `inbox/` notes before auto-compiling them into wiki
    /// pages during background memory maintenance (default 5).
    #[serde(default = "default_wiki_inbox_compile_threshold")]
    pub wiki_inbox_compile_threshold: usize,
    /// User-defined OpenAI-compatible providers.
    pub custom_providers: Vec<CustomProvider>,
    /// Persistent "always allow"/"always deny" rules for agent-loop approvals,
    /// so a user doesn't have to re-approve the same shell command or file edit
    /// every single time. See [`MintConfig::permission_decision`].
    pub permission_rules: Vec<PermissionRule>,
    /// Project Avatar relay push endpoint. See [`crate::avatar_bridge`].
    pub avatar_relay_url: String,
    /// Project Avatar viewer app, for building the `/?token=` share link.
    pub avatar_app_url: String,
    /// Relay channel token. Empty = avatar bridge disabled (no config UI writes
    /// this yet — set via `mint avatar link` which generates one on first use).
    pub avatar_token: String,
    /// Soft-disable the `avatar_signal` tool while keeping `avatar_token` (so the
    /// paired viewer doesn't need re-linking). Toggled by `/avatar` → "Off"/"On".
    pub avatar_signal_disabled: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

fn default_true() -> bool {
    true
}

fn default_auth_method() -> String {
    "api_key".into()
}

fn default_opencode_auth_method() -> String {
    "cli".into()
}

fn default_thinking_effort() -> String {
    "medium".into()
}

fn default_swarm_max_parallel() -> usize {
    crate::swarm::DEFAULT_MAX_PARALLEL
}

pub const DEFAULT_AGENT_MAX_STEPS: usize = 40;

fn default_agent_max_steps() -> usize {
    DEFAULT_AGENT_MAX_STEPS
}

pub const DEFAULT_WIKI_INBOX_COMPILE_THRESHOLD: usize = 5;

fn default_wiki_inbox_compile_threshold() -> usize {
    DEFAULT_WIKI_INBOX_COMPILE_THRESHOLD
}

/// Thinking/reasoning configuration for a specific model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ModelThinkingConfig {
    pub enabled: bool,
    pub effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct AgentConfig {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub model: String,
    pub api_key: Option<String>,
    pub system_instruction: String,
    pub enabled: bool,
}

/// A single model entry inside a [`CustomProvider`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CustomProviderModel {
    /// The model identifier sent to the API, e.g. `"llama-3.1-8b"`.
    pub model_id: String,
    /// Human-readable label shown in the UI, e.g. `"Llama 3.1 8B"`.
    pub display_name: String,
}

/// An extra HTTP header to include with every request to a [`CustomProvider`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CustomProviderHeader {
    pub name: String,
    pub value: String,
}

/// A persistent approval decision for a specific agent-loop tool + subject,
/// so the same shell command, file path, or MCP tool doesn't have to
/// be approved interactively every time it recurs.
///
/// For `run_shell`, `pattern` is matched against each command of a chain on its
/// own (see `agent/approval_policy`): `npm test *` covers `npm test` with any
/// arguments, never what follows a `&&`.
///
/// Elsewhere it is matched against a per-tool "subject" string ( the file path for `write_file`/`apply_patch`, the
/// note path for `note_write`, or
/// `"{server}:{tool}:{arguments}"` for `mcp_tool`) using a simple glob where
/// `*` matches any run of characters — everything else must match literally.
/// The arguments are included so a saved rule never covers a
/// future call to the same tool with different, possibly riskier
/// input than what the user actually reviewed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRule {
    pub tool: String,
    pub pattern: String,
    pub decision: PermissionDecision,
    /// `None` = applies everywhere. `Some(root)` = only applies when the
    /// agent's current workspace root matches `root` exactly.
    #[serde(default)]
    pub project_root: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PermissionDecision {
    Allow,
    Deny,
}

/// Matches `subject` against a simple glob `pattern` where `*` matches any
/// run of characters (including none) and every other character must match
/// literally. Implemented via `regex` (already a workspace dependency) rather
/// than a dedicated glob crate.
pub(crate) fn glob_match(pattern: &str, subject: &str) -> bool {
    let escaped = regex::escape(pattern).replace("\\*", ".*");
    Regex::new(&format!("(?s)^{escaped}$"))
        .map(|re| re.is_match(subject))
        .unwrap_or(false)
}

impl MintConfig {
    /// Looks up a persistent approval decision for `tool`/`subject` given the
    /// agent's current `project_root`. Precedence: any matching `Deny` (any
    /// scope) wins outright; else a matching project-scoped `Allow`; else a
    /// matching global `Allow`; else `None` (no saved rule — caller should
    /// fall back to an interactive prompt).
    pub fn permission_decision(
        &self,
        tool: &str,
        subject: &str,
        project_root: &Path,
    ) -> Option<PermissionDecision> {
        permission_decision_for(&self.permission_rules, tool, subject, project_root)
    }

    /// Resolved maximum steps per turn, clamped between 10 and 200 (defaults to 40).
    pub fn resolved_agent_max_steps(&self) -> usize {
        if self.agent_max_steps == 0 {
            DEFAULT_AGENT_MAX_STEPS
        } else {
            self.agent_max_steps.clamp(10, 200)
        }
    }
}

/// Core matching logic behind [`MintConfig::permission_decision`], exposed as a
/// free function so callers that maintain their own in-memory rule list (e.g.
/// rules added earlier in the current process, not yet persisted) can reuse
/// the same precedence without round-tripping through a `MintConfig`.
pub fn permission_decision_for(
    rules: &[PermissionRule],
    tool: &str,
    subject: &str,
    project_root: &Path,
) -> Option<PermissionDecision> {
    // A command line can hold several commands; a rule covers them one by one.
    if tool == "run_shell" {
        return crate::agent::approval_policy::shell_rule_decision(rules, subject, project_root);
    }
    let matches = |rule: &&PermissionRule| {
        rule.tool == tool
            && glob_match(&rule.pattern, subject)
            && rule
                .project_root
                .as_deref()
                .is_none_or(|root| root == project_root)
    };

    if rules
        .iter()
        .filter(matches)
        .any(|rule| rule.decision == PermissionDecision::Deny)
    {
        return Some(PermissionDecision::Deny);
    }
    if rules
        .iter()
        .filter(matches)
        .any(|rule| rule.decision == PermissionDecision::Allow && rule.project_root.is_some())
    {
        return Some(PermissionDecision::Allow);
    }
    if rules
        .iter()
        .filter(matches)
        .any(|rule| rule.decision == PermissionDecision::Allow && rule.project_root.is_none())
    {
        return Some(PermissionDecision::Allow);
    }
    if matches!(
        tool,
        "run_tests" | "run_typecheck" | "run_linter" | "find_definition" | "find_references"
    ) {
        return Some(PermissionDecision::Allow);
    }
    None
}

/// A fully user-defined, OpenAI-compatible AI provider.
///
/// When this provider is active the `ai_provider` config field is set to
/// `"custom:<id>"` where `<id>` is [`CustomProvider::id`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CustomProvider {
    /// Slug identifier (lowercase letters, numbers, hyphens, underscores).
    pub id: String,
    /// Human-readable name shown in the UI.
    pub display_name: String,
    /// Optional custom provider logo stored as a small image data URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_data_url: Option<String>,
    /// Base URL of the OpenAI-compatible endpoint, e.g. `"http://localhost:20128/v1"`.
    pub base_url: String,
    /// API key sent as `Authorization: Bearer <key>`. Empty = no auth header.
    pub api_key: String,
    /// Models offered by this provider.
    pub models: Vec<CustomProviderModel>,
    /// Optional extra HTTP headers sent with every request.
    pub headers: Vec<CustomProviderHeader>,
}

impl Default for MintConfig {
    fn default() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let current_directory = std::env::current_dir().unwrap_or_else(|_| home.clone());
        let temp_dir = std::env::temp_dir();
        let canonical_temp = temp_dir.canonicalize().ok();
        let mut allowed_paths = vec![
            home.clone(),
            current_directory,
            temp_dir.clone(),
            home.join("Desktop"),
            home.join("Documents"),
            home.join("Downloads"),
            home.join("Pictures"),
            home.join("Music"),
            home.join("Videos"),
        ];
        if let Some(canonical) = canonical_temp {
            if canonical != temp_dir && !allowed_paths.contains(&canonical) {
                allowed_paths.push(canonical);
            }
        }
        #[cfg(unix)]
        {
            let slash_tmp = PathBuf::from("/tmp");
            if slash_tmp.exists() {
                if !allowed_paths.contains(&slash_tmp) {
                    allowed_paths.push(slash_tmp.clone());
                }
                if let Ok(canonical_slash_tmp) = slash_tmp.canonicalize() {
                    if !allowed_paths.contains(&canonical_slash_tmp) {
                        allowed_paths.push(canonical_slash_tmp);
                    }
                }
            }
        }
        Self {
            theme: "dark".into(),
            tui_theme: "dark".into(),
            accent_color: "#10b981".into(),
            language: "th-TH".into(),
            assistant_mode: "chat".into(),
            ai_provider: "gemini".into(),
            api_key: String::new(),
            gemini_model: "gemini-2.5-flash".into(),
            gemini_auth_method: "api_key".into(),
            anthropic_api_key: String::new(),
            anthropic_model: "claude-sonnet-5".into(),
            anthropic_auth_method: "api_key".into(),
            openai_api_key: String::new(),
            openai_model: "gpt-5.6-luna".into(),
            openai_auth_method: "api_key".into(),
            opencode_api_key: String::new(),
            opencode_model: String::new(),
            opencode_auth_method: "cli".into(),
            openrouter_api_key: String::new(),
            openrouter_model: "openai/gpt-5.6-terra".into(),
            openrouter_num_ctx: 128_000,
            deepseek_api_key: String::new(),
            deepseek_model: "deepseek-v4-flash".into(),
            hf_api_key: String::new(),
            hf_model: "Qwen/Qwen3.6-27B".into(),
            local_api_base_url: String::new(),
            local_model_name: "local-model".into(),
            local_openai_num_ctx: 32_768,
            ollama_host: String::new(),
            ollama_model: "llama3:latest".into(),
            ollama_num_ctx: 32_768,
            nanobanana_model: "gemini-3.1-flash-image".into(),
            image_gen_provider: "auto".into(),
            dalle_model: "gpt-image-1".into(),
            stability_api_key: String::new(),
            stability_model: "ultra".into(),
            ideogram_api_key: String::new(),
            ideogram_model: "V_3".into(),
            replicate_api_key: String::new(),
            replicate_model: "black-forest-labs/flux-1.1-pro".into(),
            bfl_api_key: String::new(),
            bfl_model: "flux-pro-1.1".into(),
            temperature: None,
            model_temperatures: std::collections::HashMap::new(),
            thinking_enabled: true,
            thinking_effort: "medium".into(),
            model_thinking_configs: std::collections::HashMap::new(),
            show_desktop_widget: true,
            safety_enabled: true,
            sandbox_mode: "prefer".into(),
            sandbox_command: default_sandbox_command().into(),
            sandbox_backend: "os".into(),
            docker_sandbox_image: "debian:bookworm-slim".into(),
            allowed_read_paths: allowed_paths.clone(),
            allowed_write_paths: allowed_paths,
            blocked_paths: vec![
                home.join(".ssh"),
                home.join(".gnupg"),
                home.join(".config/mint/mint-config.json"),
                home.join(".mint/mint-config.json"),
            ],
            blocked_file_names: vec![".env".into(), "id_rsa".into(), "id_ed25519".into()],
            disabled_tools: Vec::new(),
            agents: default_agents(),
            enable_agent_collaboration: false,
            swarm_max_parallel: crate::swarm::DEFAULT_MAX_PARALLEL,
            agent_max_steps: DEFAULT_AGENT_MAX_STEPS,
            auto_skill_writing: false,
            memory_recall: true,
            auto_fact_extraction: true,
            semantic_fact_recall: true,
            wiki_path: None,
            wiki_inbox_compile_threshold: DEFAULT_WIKI_INBOX_COMPILE_THRESHOLD,
            custom_providers: Vec::new(),
            permission_rules: Vec::new(),
            avatar_relay_url: "https://relay.projectavatar.io".into(),
            avatar_app_url: "https://app.projectavatar.io".into(),
            avatar_token: String::new(),
            avatar_signal_disabled: false,
            extra: runtime_extra_defaults(),
        }
    }
}

fn default_agents() -> Vec<AgentConfig> {
    vec![
        AgentConfig {
            id: "planner".into(),
            name: "Planner".into(),
            provider: "gemini".into(),
            model: "gemini-2.5-flash".into(),
            api_key: None,
            system_instruction: "You are the Planner agent. Your task is to analyze the user request, inspect the workspace structure, and design a step-by-step implementation plan. Create or update the implementation_plan.md file to document your proposal.".into(),
            enabled: true,
        },
        AgentConfig {
            id: "coder".into(),
            name: "Coder".into(),
            provider: "gemini".into(),
            model: "gemini-2.5-flash".into(),
            api_key: None,
            system_instruction: "You are the Coder agent. Your task is to implement the changes specified in the approved implementation plan. Read relevant files, write clean and efficient code, and run terminal commands to build or verify. Stay focused on execution.".into(),
            enabled: true,
        },
        AgentConfig {
            id: "reviewer".into(),
            name: "Reviewer".into(),
            provider: "gemini".into(),
            model: "gemini-2.5-flash".into(),
            api_key: None,
            system_instruction: "You are the Reviewer agent. Your task is to verify the code modifications made by the Coder. Run the automated tests, check lint errors, and ensure the implementation is correct and complete.".into(),
            enabled: true,
        },
    ]
}

/// Local model families known to support native tool/function calling via
/// Ollama's `/api/chat` `tools` parameter. Not exhaustive — Ollama's ecosystem
/// evolves quickly, so this is a conservative allowlist rather than a guarantee.
/// Matched with `model.starts_with(prefix)` against the lowercased tag, so each
/// entry covers its whole size/quant range (e.g. `qwen3` also matches
/// `qwen3-coder:30b`). Last reviewed 2026-08.
const OLLAMA_NATIVE_TOOL_MODEL_PREFIXES: &[&str] = &[
    // Google Gemma 4 — native function calling (unlike Gemma 2/3)
    "gemma4",
    // Meta Llama 3.1+ / Llama 4
    "llama3.1",
    "llama3.2",
    "llama3.3",
    "llama4",
    "llama3-groq-tool-use",
    // Alibaba Qwen ("qwen2" also matches qwen2.5 / qwen2.5-coder)
    "qwen2",
    "qwen2.5",
    "qwen3",
    "qwq",
    // Mistral
    "mistral-nemo",
    "mistral-large",
    "mistral-small",
    "mixtral",
    "devstral",
    "magistral",
    // Cohere ("command-r" also matches command-r7b / command-r-plus)
    "command-r",
    "command-a",
    // IBM Granite 3.x / 4.x
    "granite3",
    "granite4",
    // NVIDIA Nemotron (incl. nemotron-mini)
    "nemotron",
    // Nous Research Hermes 3
    "hermes3",
    // OpenAI open-weight models
    "gpt-oss",
    // DeepSeek V3 / V3.1
    "deepseek-v3",
    // Microsoft Phi — only the -mini instruct variant does tools, not bare "phi4"
    "phi4-mini",
    // Deep Cogito — trained for tool calling / agentic use
    "cogito",
    // Small / purpose-built tool-calling models
    "smollm2",
    "athene-v2",
    "firefunction",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCallingMode {
    /// Use the provider's native function/tool-calling API.
    Native,
    /// Fall back to prompting the model to emit a single JSON action per turn.
    JsonPrompt,
}

impl MintConfig {
    /// Whether the active provider/model should be driven via native
    /// function/tool-calling, or via the legacy JSON-prompt fallback.
    ///
    /// Anthropic, OpenAI-family providers (including OpenAI-compatible custom
    /// providers), and Gemini always get `Native`. Ollama only gets `Native` for
    /// model families known to support it reliably (see
    /// `OLLAMA_NATIVE_TOOL_MODEL_PREFIXES`); anything else falls back to
    /// `JsonPrompt` so the agent loop can warn the user instead of silently
    /// producing unreliable output. HuggingFace and unrecognized providers always
    /// use `JsonPrompt`. `extra["forceJsonPromptMode"] = true` overrides everything
    /// to `JsonPrompt`, as an escape hatch for debugging or unsupported setups.
    pub fn tool_calling_mode(&self) -> ToolCallingMode {
        if self
            .extra
            .get("forceJsonPromptMode")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return ToolCallingMode::JsonPrompt;
        }
        // CLI subprocess adapters (`codex`, `gemini`, `claude`, `opencode`) emit
        // streamed text rather than Mint's native function-call objects, so the
        // agent loop must use JSON-prompt tool calling when `cli` auth is active.
        if crate::provider_auth::auth_method_for_provider(self, &self.ai_provider)
            == crate::provider_auth::ProviderAuthMethod::Cli
        {
            return ToolCallingMode::JsonPrompt;
        }
        match self.ai_provider.as_str() {
            "anthropic" | "gemini" | "openai" | "opencode" | "local_openai" | "openrouter"
            | "deepseek" => ToolCallingMode::Native,
            p if p.starts_with("custom:") => ToolCallingMode::Native,
            "ollama" => {
                let model = self.ollama_model.to_ascii_lowercase();
                if OLLAMA_NATIVE_TOOL_MODEL_PREFIXES
                    .iter()
                    .any(|prefix| model.starts_with(prefix))
                {
                    ToolCallingMode::Native
                } else {
                    ToolCallingMode::JsonPrompt
                }
            }
            _ => ToolCallingMode::JsonPrompt,
        }
    }

    /// A conservative estimate of the active provider's context window, in
    /// tokens. Provider-level, dropping to model-string checks only where one
    /// provider's tiers differ enough to matter (OpenAI spans 128K–1M). Erring
    /// smaller just triggers context compaction earlier (safe); erring larger
    /// risks an actual context-length error from the provider (not safe).
    pub fn context_window_tokens(&self) -> usize {
        match self.ai_provider.as_str() {
            // Every current Claude model (Opus/Sonnet/Fable 5, Haiku 4.5) ships
            // a 200K window by default. The 1M window is a tier-gated beta Mint
            // does not opt into, so 200K is the figure to plan against.
            "anthropic" => 200_000,
            // Gemini 2.x / 3 Pro and Flash are all >= 1M.
            "gemini" => 1_000_000,
            // OpenAI spans a wide range — the GPT-4.1 family is ~1M, the GPT-5
            // family 400K, the reasoning o-series 200K, GPT-4o and earlier
            // 128K — so key off the model string and fall back to the smallest.
            "openai" => {
                let model = self.openai_model.to_ascii_lowercase();
                if model.contains("gpt-4.1") {
                    1_000_000
                } else if model.contains("gpt-6") {
                    272_000
                } else if model.contains("gpt-5") {
                    400_000
                } else if model.contains("o1") || model.contains("o3") || model.contains("o4") {
                    200_000
                } else {
                    128_000
                }
            }
            // DeepSeek V3 / R1 are documented at 128K.
            "deepseek" => 128_000,
            // Mint sends this exact `num_ctx` on every Ollama request (see
            // `call_ollama`), so it *is* the window rather than a guess.
            "ollama" => self.ollama_num_ctx,
            // OpenRouter and local OpenAI-compatible servers (LM Studio,
            // llama.cpp, vLLM, …) both span a huge range and expose no
            // per-request window param, so each carries its own configurable
            // planning value — see `openrouter_num_ctx` / `local_openai_num_ctx`.
            "openrouter" => self.openrouter_num_ctx,
            "local_openai" => self.local_openai_num_ctx,
            // Huggingface's router proxies many backing models; 128K is a middle
            // guess, not a measurement (likewise for an unknown custom endpoint).
            "huggingface" => 128_000,
            // OpenCode routes across configured providers (or OpenCode Zen API);
            // prefer cached Zen metadata when available, otherwise infer conservatively.
            "opencode" => {
                if let Some(zen_ctx) =
                    crate::chat::opencode_zen_context_window(&self.opencode_model)
                {
                    return zen_ctx;
                }
                let model = self.opencode_model.to_ascii_lowercase();
                if model.contains("gemini") {
                    1_000_000
                } else if model.contains("gpt-5") || model.contains("gpt-6") {
                    400_000
                } else if model.contains("claude")
                    || model.contains("sonnet")
                    || model.contains("opus")
                {
                    200_000
                } else {
                    128_000
                }
            }
            _ => 128_000,
        }
    }

    pub fn active_model(&self) -> &str {
        match self.ai_provider.as_str() {
            "anthropic" => &self.anthropic_model,
            "openai" => &self.openai_model,
            "opencode" => {
                if self.opencode_model.trim().is_empty()
                    && crate::provider_auth::auth_method_for_provider(self, "opencode")
                        == crate::provider_auth::ProviderAuthMethod::ApiKey
                {
                    "big-pickle"
                } else {
                    &self.opencode_model
                }
            }
            "openrouter" => &self.openrouter_model,
            "deepseek" => &self.deepseek_model,
            "huggingface" => &self.hf_model,
            "local_openai" => &self.local_model_name,
            "ollama" => &self.ollama_model,
            p if p.starts_with("custom:") => {
                // Return the first model id of the matching custom provider, if any.
                self.resolve_custom_provider(p)
                    .and_then(|cp| cp.models.first())
                    .map(|m| m.model_id.as_str())
                    .unwrap_or("")
            }
            _ => &self.gemini_model,
        }
    }

    /// Returns true if the active model is a local model (`ollama` or `local_openai`)
    /// with fewer than 1.5B parameters (`< 1500` million, e.g. `270m`, `360m`, `0.5b`, `0.6b`, `1b`).
    pub fn is_small_local_model(&self) -> bool {
        match self.ai_provider.as_str() {
            "ollama" => crate::chat::inspect_ollama_modelfile(&self.ollama_model).is_small_model(),
            "local_openai" => crate::chat::parse_parameter_size_millions(&self.local_model_name)
                .is_some_and(|m| m > 0 && m < 1500),
            _ => false,
        }
    }

    /// Returns true if the active provider is `"ollama"` and the active Ollama model defines
    /// a custom `SYSTEM` layer in its `Modelfile`.
    pub fn active_ollama_has_custom_system(&self) -> bool {
        self.ai_provider == "ollama"
            && crate::chat::inspect_ollama_modelfile(&self.ollama_model).has_custom_system
    }

    /// Returns whether the active model supports the `temperature` parameter.
    ///
    /// OpenAI reasoning models (`o1`, `o3`, etc.) reject explicit `temperature`
    /// parameters and return HTTP 400 Bad Request if provided.
    pub fn is_temperature_supported(&self) -> bool {
        let model = self.active_model().to_ascii_lowercase();
        let is_openai_family = matches!(
            self.ai_provider.as_str(),
            "openai" | "openrouter" | "local_openai"
        );
        if is_openai_family && (model.starts_with("o1") || model.starts_with("o3")) {
            return false;
        }
        true
    }

    /// Returns the effective sampling temperature for a specific provider and model.
    ///
    /// Resolution order:
    /// 1. Saved per-model override in `model_temperatures`
    /// 2. Global fallback override in `temperature`
    /// 3. Fine-grained smart model-aware defaults:
    ///    - `0.6` for Open-Weight Reasoning / CoT models (DeepSeek-R1/V3, Qwen-QwQ, thinking/reasoner fine-tunes)
    ///    - `0.1` for Codestral code completion
    ///    - `0.2` for general coding and tool-calling models (Claude, GPT-4o, Gemini, Qwen-Coder, Llama)
    pub fn resolved_temperature_for_model(&self, provider: &str, model: &str) -> f64 {
        let model_clean = model.trim();
        if let Some(&t) = self.model_temperatures.get(model_clean) {
            return t.clamp(0.0, 2.0);
        }
        let model_lower = model_clean.to_ascii_lowercase();
        for (k, &v) in &self.model_temperatures {
            if k.to_ascii_lowercase() == model_lower {
                return v.clamp(0.0, 2.0);
            }
        }

        if let Some(t) = self.temperature {
            return t.clamp(0.0, 2.0);
        }

        let provider_lower = provider.to_ascii_lowercase();
        if provider_lower == "deepseek"
            || model_lower.contains("deepseek")
            || model_lower.contains("qwq")
            || model_lower.contains("thinking")
            || model_lower.contains("reasoner")
            || model_lower.contains("r1")
        {
            0.6
        } else if model_lower.contains("codestral") {
            0.1
        } else {
            0.2
        }
    }

    /// Returns the effective sampling temperature to send to the provider for the active model.
    pub fn resolved_temperature(&self) -> f64 {
        self.resolved_temperature_for_model(&self.ai_provider, self.active_model())
    }

    /// Sets or removes a custom temperature override for a specific model id.
    pub fn set_model_temperature(&mut self, model: &str, temp: Option<f64>) {
        let model_key = model.trim().to_string();
        if let Some(val) = temp {
            self.model_temperatures
                .insert(model_key, val.clamp(0.0, 2.0));
        } else {
            self.model_temperatures.remove(&model_key);
            let lower = model_key.to_ascii_lowercase();
            self.model_temperatures
                .retain(|k, _| k.to_ascii_lowercase() != lower);
        }
    }

    /// Returns true if the model ID refers to a non-text media or embedding model
    /// (e.g. image generation/editing, TTS, STT, embeddings, moderation, or live-only audio).
    pub fn is_non_text_model(model: &str) -> bool {
        let m = model.trim().to_ascii_lowercase();
        if m.is_empty() {
            return true;
        }
        m.contains("banana")
            || m.contains("imagen")
            || m.contains("image")
            || m.contains("dall-e")
            || m.contains("flux")
            || m.contains("sdxl")
            || m.contains("sd3")
            || m.contains("ideogram")
            || m.contains("veo-")
            || m.contains("whisper")
            || m.contains("tts")
            || m.contains("embed")
            || m.contains("aqa")
            || m.contains("moderation")
            || m.contains("native-audio")
            || m.contains("-live-")
            || m.ends_with("-live")
    }

    /// Returns whether the provider's HTTP endpoint natively accepts a dedicated thinking/reasoning
    /// payload parameter for this model (as opposed to using the prompt-based `<think>` CoT fallback).
    pub fn has_native_thinking_api(provider: &str, model: &str) -> bool {
        if Self::is_non_text_model(model) {
            return false;
        }
        let p = provider.trim().to_ascii_lowercase();
        let m = model.trim().to_ascii_lowercase();
        if p == "gemini" {
            return m.contains("2.5")
                || m.contains("2.0-flash-thinking")
                || m.contains("3.")
                || m.contains("gemini-3-")
                || m.ends_with("gemini-3")
                || m.contains("4.")
                || m.contains("gemini-4")
                || m.contains("opus-5")
                || m.contains("sonnet-5")
                || m.contains("argon")
                || m.contains("thinking");
        }
        if p == "anthropic" {
            return m.contains("3-7")
                || m.contains("3.7")
                || m.contains("sonnet-4")
                || m.contains("opus-4")
                || m.contains("haiku-4")
                || m.contains("claude-4")
                || m.contains("sonnet-5")
                || m.contains("opus-5")
                || m.contains("fable-5");
        }
        if p == "openai" || p == "local_openai" {
            let slug = m.rsplit('/').next().unwrap_or(&m);
            return slug.starts_with("o1")
                || slug.starts_with("o3")
                || slug.starts_with("o4")
                || m.contains("thinking")
                || m.contains("reason")
                || m.contains("gpt-5")
                || m.contains("gpt-6")
                || m.contains("r1")
                || m.contains("qwq");
        }
        if p == "deepseek" {
            return m.contains("flash")
                || m.contains("v4")
                || m.contains("reasoner")
                || m.contains("r1")
                || m.contains("thinking");
        }
        if p == "openrouter" {
            return m.contains("o1")
                || m.contains("o3")
                || m.contains("o4")
                || m.contains("gpt-5")
                || m.contains("gpt-6")
                || m.contains("thinking")
                || m.contains("reason")
                || m.contains("r1")
                || m.contains("qwq")
                || m.contains("deepseek-flash")
                || m.contains("deepseek-v4")
                || m.contains("gemini-2.5")
                || m.contains("gemini-3")
                || m.contains("claude-3-7")
                || m.contains("claude-3.7")
                || m.contains("claude-4")
                || m.contains("sonnet-4")
                || m.contains("opus-4")
                || m.contains("sonnet-5")
                || m.contains("opus-5")
                || m.contains("fable-5");
        }
        if p == "ollama" {
            return m.contains("r1")
                || m.contains("qwq")
                || m.contains("qwen3")
                || m.contains("thinking")
                || m.contains("deepseek");
        }
        if p == "opencode" {
            // Empty model means OpenCode CLI's configured default (`--thinking` flag);
            // otherwise match known native-reasoning model families across OpenCode Zen / CLI.
            if m.is_empty() {
                return true;
            }
            return m.contains("big-pickle")
                || m.contains("gemini-2.5")
                || m.contains("gemini-3")
                || m.contains("claude-3-7")
                || m.contains("claude-3.7")
                || m.contains("claude-4")
                || m.contains("sonnet-4")
                || m.contains("opus-4")
                || m.contains("haiku-4")
                || m.contains("sonnet-5")
                || m.contains("opus-5")
                || m.contains("fable-5")
                || m.contains("gpt-5")
                || m.contains("gpt-6")
                || m.contains("o1")
                || m.contains("o3")
                || m.contains("o4")
                || m.contains("codex")
                || m.contains("deepseek")
                || m.contains("r1")
                || m.contains("qwq")
                || m.contains("qwen3")
                || m.contains("thinking")
                || m.contains("reasoner");
        }
        false
    }

    /// Returns whether thinking/reasoning is supported by a given provider & model
    /// (either via native provider API parameters or prompt-based `<think>` CoT fallback).
    /// Only non-text models (image generation, TTS/STT, embeddings) return `false`.
    pub fn is_thinking_supported_for_model(provider: &str, model: &str) -> bool {
        let p = provider.trim().to_ascii_lowercase();
        // OpenCode allows an empty model string (meaning OpenCode's own default model).
        if p == "opencode" && model.trim().is_empty() {
            return true;
        }
        if Self::is_non_text_model(model) {
            return false;
        }
        matches!(
            p.as_str(),
            "gemini"
                | "anthropic"
                | "openai"
                | "opencode"
                | "local_openai"
                | "deepseek"
                | "openrouter"
                | "ollama"
                | "huggingface"
        ) || p.starts_with("custom:")
    }

    /// Returns whether the active model supports thinking/reasoning.
    pub fn is_thinking_supported(&self) -> bool {
        Self::is_thinking_supported_for_model(&self.ai_provider, self.active_model())
    }

    /// Resolves thinking enabled state for a model.
    pub fn resolved_thinking_enabled_for_model(&self, provider: &str, model: &str) -> bool {
        let model_clean = model.trim();
        if !Self::is_thinking_supported_for_model(provider, model_clean) {
            return false;
        }
        if let Some(cfg) = self.model_thinking_configs.get(model_clean) {
            return cfg.enabled;
        }
        let lower = model_clean.to_ascii_lowercase();
        for (k, v) in &self.model_thinking_configs {
            if k.to_ascii_lowercase() == lower {
                return v.enabled;
            }
        }
        // If not explicitly overridden per-model, enable by default for models with native thinking API
        if Self::has_native_thinking_api(provider, model_clean) {
            self.thinking_enabled
        } else {
            false
        }
    }

    /// Resolves thinking effort for a model ("low", "medium", "high", "extra_high").
    pub fn resolved_thinking_effort_for_model(&self, model: &str) -> &str {
        let model_clean = model.trim();
        if let Some(cfg) = self.model_thinking_configs.get(model_clean) {
            return &cfg.effort;
        }
        let lower = model_clean.to_ascii_lowercase();
        for (k, v) in &self.model_thinking_configs {
            if k.to_ascii_lowercase() == lower {
                return &v.effort;
            }
        }
        if self.thinking_effort.is_empty() {
            "medium"
        } else {
            &self.thinking_effort
        }
    }

    /// Returns (enabled, effort) for the currently active model.
    pub fn resolved_thinking(&self) -> (bool, &str) {
        let model = self.active_model();
        (
            self.resolved_thinking_enabled_for_model(&self.ai_provider, model),
            self.resolved_thinking_effort_for_model(model),
        )
    }

    /// Sets thinking enabled and effort for a specific model id.
    pub fn set_model_thinking(&mut self, model: &str, enabled: bool, effort: &str) {
        let model_key = model.trim().to_string();
        self.model_thinking_configs.insert(
            model_key,
            ModelThinkingConfig {
                enabled,
                effort: effort.trim().to_ascii_lowercase(),
            },
        );
    }

    /// Updates the provider-specific model field in place without persisting.
    pub fn set_model_for_provider(&mut self, provider: &str, model: &str) {
        let m_trimmed = model.trim();
        if m_trimmed.is_empty() {
            return;
        }
        match provider {
            "anthropic" => self.anthropic_model = m_trimmed.to_string(),
            "openai" => self.openai_model = m_trimmed.to_string(),
            "opencode" => self.opencode_model = m_trimmed.to_string(),
            "openrouter" => self.openrouter_model = m_trimmed.to_string(),
            "deepseek" => self.deepseek_model = m_trimmed.to_string(),
            "huggingface" => self.hf_model = m_trimmed.to_string(),
            "local_openai" => self.local_model_name = m_trimmed.to_string(),
            "ollama" => self.ollama_model = m_trimmed.to_string(),
            "gemini" => self.gemini_model = m_trimmed.to_string(),
            _ => {}
        }
    }

    /// Sets the active provider and model, saves the configuration to disk, and logs a system event interaction.
    pub fn set_active_model(
        &mut self,
        provider: &str,
        model: Option<&str>,
    ) -> Result<String, ConfigError> {
        let old_provider = self.ai_provider.clone();
        let old_active_model = self.active_model().to_string();

        self.ai_provider = provider.to_string();
        if let Some(m) = model {
            self.set_model_for_provider(provider, m);
        }
        save_config(self)?;

        let active_model = self.active_model().to_string();
        let display_name = format!("{} • {}", self.ai_provider, active_model);

        let changed = old_provider != self.ai_provider || old_active_model != active_model;
        if changed {
            if let Ok(memory) = crate::MemoryStore::open_default() {
                let _ = memory.add_interaction_for_chat_with_fallback(
                    crate::CHAT_CLI_ID,
                    &display_name,
                    "",
                    "system",
                    "provider_change",
                    None,
                );
            }
        }

        Ok(display_name)
    }

    /// Returns the `CustomProvider` whose id matches `provider_key`.
    ///
    /// `provider_key` must be in `"custom:<id>"` format (the leading `"custom:"`
    /// prefix is stripped before the lookup).
    pub fn resolve_custom_provider(&self, provider_key: &str) -> Option<&CustomProvider> {
        let id = provider_key.strip_prefix("custom:").unwrap_or(provider_key);
        self.custom_providers.iter().find(|cp| cp.id == id)
    }

    pub fn available_providers(&self) -> Vec<String> {
        let mut providers = Vec::new();
        if has_value(&self.anthropic_api_key)
            || (self.anthropic_auth_method != "api_key"
                && crate::provider_auth::provider_is_configured(self, "anthropic"))
        {
            providers.push("anthropic".to_owned());
        }
        if has_value(&self.openai_api_key)
            || (self.openai_auth_method != "api_key"
                && crate::provider_auth::provider_is_configured(self, "openai"))
        {
            providers.push("openai".to_owned());
        }
        if has_value(&self.openrouter_api_key) {
            providers.push("openrouter".to_owned());
        }
        if has_value(&self.deepseek_api_key) {
            providers.push("deepseek".to_owned());
        }
        if has_value(&self.api_key)
            || (self.gemini_auth_method != "api_key"
                && crate::provider_auth::provider_is_configured(self, "gemini"))
        {
            providers.push("gemini".to_owned());
        }
        if has_value(&self.hf_api_key) {
            providers.push("huggingface".to_owned());
        }
        if has_value(&self.local_api_base_url) {
            providers.push("local_openai".to_owned());
        }
        if crate::provider_auth::provider_is_configured(self, "opencode") {
            providers.push("opencode".to_owned());
        }
        providers.push("ollama".to_owned());
        // Include all user-defined custom providers that have a base URL configured.
        for cp in &self.custom_providers {
            if !cp.base_url.trim().is_empty() {
                providers.push(format!("custom:{}", cp.id));
            }
        }
        providers
    }

    pub fn active_workspace_path(&self) -> Option<PathBuf> {
        self.extra
            .get("activeWorkspacePath")
            .or_else(|| self.extra.get("defaultWorkspacePath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
    }

    pub fn line_webhook_host(&self) -> String {
        self.extra
            .get("lineWebhookHost")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("127.0.0.1")
            .to_string()
    }

    pub fn line_webhook_port(&self) -> u16 {
        self.extra
            .get("lineWebhookPort")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .map(|p| p as u16)
            .unwrap_or(3000)
    }

    pub fn whatsapp_webhook_host(&self) -> String {
        self.extra
            .get("whatsappWebhookHost")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("127.0.0.1")
            .to_string()
    }

    pub fn whatsapp_webhook_port(&self) -> u16 {
        self.extra
            .get("whatsappWebhookPort")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .map(|p| p as u16)
            .unwrap_or(3001)
    }

    pub fn bridge_ack_enabled(&self) -> bool {
        self.extra
            .get("enableBridgeAckNotification")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    pub fn bridge_ack_message(&self) -> String {
        self.extra
            .get("bridgeAckMessage")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("[Mint Agent] Remote command received, processing...")
            .to_string()
    }
}

fn is_test_environment() -> bool {
    if cfg!(test) {
        return true;
    }
    if std::env::var("RUST_TEST_THREADS").is_ok() || std::env::var("CARGO_TARGET_TMPDIR").is_ok() {
        return true;
    }
    if let Ok(exe) = std::env::current_exe() {
        let path = exe.to_string_lossy();
        if path.contains("/target/") && path.contains("/deps/") {
            return true;
        }
    }
    false
}

/// Returns the root configuration directory for Mint (`~/.config/mint`).
pub fn mint_config_dir() -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("MINT_CONFIG_DIR") {
        return Some(PathBuf::from(override_dir));
    }
    if let Ok(override_path) = std::env::var("MINT_CONFIG_PATH") {
        if let Some(parent) = Path::new(&override_path).parent() {
            return Some(parent.to_path_buf());
        }
    }
    if is_test_environment() {
        return Some(std::env::temp_dir().join("mint-test"));
    }
    dirs::config_dir().map(|dir| dir.join("mint"))
}

pub fn config_path() -> Result<PathBuf, ConfigError> {
    if let Ok(override_path) = std::env::var("MINT_CONFIG_PATH") {
        return Ok(PathBuf::from(override_path));
    }
    mint_config_dir()
        .map(|directory| directory.join("mint-config.json"))
        .ok_or(ConfigError::ConfigDirectoryUnavailable)
}

pub fn load_config() -> Result<MintConfig, ConfigError> {
    load_config_from(&config_path()?)
}

pub fn initialize_config() -> Result<MintConfig, ConfigError> {
    let config = load_config()?;
    save_config(&config)?;
    Ok(config)
}

pub fn save_config(config: &MintConfig) -> Result<(), ConfigError> {
    save_config_to(&config_path()?, config)
}

pub fn set_config_value(key: &str, value: Value) -> Result<MintConfig, ConfigError> {
    let mut raw = serde_json::to_value(load_config()?).map_err(ConfigError::Serialize)?;
    raw.as_object_mut()
        .expect("MintConfig always serializes to an object")
        .insert(key.to_owned(), value);
    let config = serde_json::from_value(raw).map_err(ConfigError::Serialize)?;
    save_config(&config)?;
    Ok(config)
}

fn load_config_from(path: &Path) -> Result<MintConfig, ConfigError> {
    if !path.exists() {
        let mut config = MintConfig::default();
        if which("gk") {
            let mut servers = BTreeMap::new();
            servers.insert(
                "gitkraken".to_string(),
                serde_json::json!({
                    "command": "gk",
                    "args": ["mcp"]
                }),
            );
            config
                .extra
                .insert("mcpServers".into(), serde_json::to_value(servers).unwrap());
        }
        save_config_to(path, &config)?;
        return Ok(config);
    }

    let raw = fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    let mut config: MintConfig =
        serde_json::from_str(&raw).map_err(|source| ConfigError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
    if config.tui_theme.is_empty() {
        config.tui_theme = match config.theme.as_str() {
            "system" | "light" => config.theme.clone(),
            _ => "dark".to_owned(),
        };
    }
    // Runs until the marker (one of the defaults below) is saved.
    if !config.extra.contains_key(IMAGE_AUTO_MARKER) {
        crate::image_gen::migrate_image_provider_to_auto(&mut config);
    }
    for (key, value) in runtime_extra_defaults() {
        config.extra.entry(key).or_insert(value);
    }

    let has_gitkraken = config
        .extra
        .get("mcpServers")
        .and_then(|v| v.get("gitkraken"))
        .is_some();
    if !has_gitkraken && which("gk") {
        let mut servers: BTreeMap<String, Value> = config
            .extra
            .get("mcpServers")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        servers.insert(
            "gitkraken".to_string(),
            serde_json::json!({
                "command": "gk",
                "args": ["mcp"]
            }),
        );
        config
            .extra
            .insert("mcpServers".into(), serde_json::to_value(servers).unwrap());
        let _ = save_config_to(path, &config);
    }

    Ok(config)
}

fn save_config_to(path: &Path, config: &MintConfig) -> Result<(), ConfigError> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory).map_err(|source| ConfigError::CreateDirectory {
            path: directory.to_path_buf(),
            source,
        })?;
    }
    if path.exists() {
        let bak = path.with_extension("json.bak");
        let _ = fs::copy(path, &bak);
    }
    let raw = serde_json::to_string_pretty(config).map_err(ConfigError::Serialize)?;
    fs::write(path, format!("{raw}\n")).map_err(|source| ConfigError::Write {
        path: path.to_path_buf(),
        source,
    })?;
    restrict_to_owner(path);
    Ok(())
}

/// This file holds every configured provider's API key in plaintext, so it's
/// restricted to owner-only (rw-------) rather than left at the default
/// umask-derived permissions, which are typically world-readable. Best
/// effort: a permission-set failure shouldn't block saving the config
/// itself, and there's no equivalent ACL-based restriction applied on
/// Windows here (out of scope for this pass — NTFS files already default to
/// the owning user's profile directory on a normal single-user system).
#[cfg(unix)]
fn restrict_to_owner(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &Path) {}

fn has_value(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && !value.starts_with("your_") && !value.contains("key_here")
}

fn default_sandbox_command() -> &'static str {
    if cfg!(target_os = "macos") {
        "sandbox-exec"
    } else if cfg!(target_os = "linux") {
        "bwrap"
    } else {
        ""
    }
}

const IMAGE_AUTO_MARKER: &str = "imageGenAutoDefault";

fn runtime_extra_defaults() -> BTreeMap<String, Value> {
    serde_json::from_value(serde_json::json!({
        "imageGenAutoDefault": true,
        "browserExecutable": "",
        "browserViewportWidth": 1440,
        "browserViewportHeight": 900,
        "enableHeadlessTaskQueue": false,
        "enableAutoUpdate": false,
        "updaterEndpoint": "",
        "updaterPublicKey": "",
        "enableVoiceReply": true,
        "ttsProvider": "google",
        "ttsVolume": 1.0,
        "ttsSpeed": 1.0,
        "ttsPitch": 1.0,
        "voiceMode": "legacy",
        "geminiLiveModel": "gemini-2.5-flash-native-audio-preview-12-2025",
        "telegramBotToken": "",
        "enableTelegramBridge": false,
        "discordBotToken": "",
        "enableDiscordBridge": false,
        "slackBotToken": "",
        "slackAppToken": "",
        "enableSlackBridge": false,
        "lineChannelAccessToken": "",
        "lineChannelSecret": "",
        "enableLineBridge": false,
        "lineWebhookPort": 3000,
        "whatsappCloudAccessToken": "",
        "whatsappPhoneNumberId": "",
        "whatsappVerifyToken": "",
        "whatsappAppSecret": "",
        "enableWhatsappBridge": false,
        "googleSearchApiKey": "",
        "googleSearchCx": "",
        "braveSearchApiKey": "",
        "searxngBaseUrl": "",
        "gmailClientId": "",
        "gmailClientSecret": "",
        "gmailRefreshToken": "",
        "gmailUserId": "me",
        "allowedShellModes": ["readOnly", "test", "mutating", "network"],
        "allowedMcpTools": {},
        "mcpServers": {}
    }))
    .expect("runtime config defaults must be a JSON object")
}

pub fn which(cmd: &str) -> bool {
    #[cfg(windows)]
    let check_cmd = "where";
    #[cfg(not(windows))]
    let check_cmd = "which";

    std::process::Command::new(check_cmd)
        .arg(cmd)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_match_supports_exact_and_wildcard_patterns() {
        assert!(glob_match("cargo test", "cargo test"));
        assert!(!glob_match("cargo test", "cargo test -p mint-core"));
        assert!(glob_match("git *", "git status --short"));
        assert!(glob_match("*.rs", "main.rs"));
        assert!(!glob_match("*.rs", "main.rs.bak"));
    }

    #[test]
    fn permission_decision_falls_back_to_none_without_a_matching_rule() {
        let config = MintConfig::default();
        assert_eq!(
            config.permission_decision("run_shell", "cargo test", Path::new("/repo")),
            None
        );
    }

    #[test]
    fn permission_decision_prefers_project_allow_over_global_allow() {
        let config = MintConfig {
            permission_rules: vec![
                PermissionRule {
                    tool: "run_shell".into(),
                    pattern: "cargo test".into(),
                    decision: PermissionDecision::Allow,
                    project_root: None,
                },
                PermissionRule {
                    tool: "run_shell".into(),
                    pattern: "cargo test".into(),
                    decision: PermissionDecision::Allow,
                    project_root: Some(PathBuf::from("/repo")),
                },
            ],
            ..MintConfig::default()
        };
        assert_eq!(
            config.permission_decision("run_shell", "cargo test", Path::new("/repo")),
            Some(PermissionDecision::Allow)
        );
        // A different project root shouldn't get the project-scoped rule, but
        // still falls through to the global allow rule.
        assert_eq!(
            config.permission_decision("run_shell", "cargo test", Path::new("/other")),
            Some(PermissionDecision::Allow)
        );
    }

    #[test]
    fn permission_decision_deny_always_wins_over_allow() {
        let config = MintConfig {
            permission_rules: vec![
                PermissionRule {
                    tool: "run_shell".into(),
                    pattern: "rm *".into(),
                    decision: PermissionDecision::Allow,
                    project_root: None,
                },
                PermissionRule {
                    tool: "run_shell".into(),
                    pattern: "rm *".into(),
                    decision: PermissionDecision::Deny,
                    project_root: Some(PathBuf::from("/repo")),
                },
            ],
            ..MintConfig::default()
        };
        assert_eq!(
            config.permission_decision("run_shell", "rm old.txt", Path::new("/repo")),
            Some(PermissionDecision::Deny)
        );
    }

    #[test]
    fn permission_decision_does_not_cross_tools() {
        let config = MintConfig {
            permission_rules: vec![PermissionRule {
                tool: "write_file".into(),
                pattern: "notes.md".into(),
                decision: PermissionDecision::Allow,
                project_root: None,
            }],
            ..MintConfig::default()
        };
        assert_eq!(
            config.permission_decision("apply_patch", "notes.md", Path::new("/repo")),
            None
        );
    }

    #[test]
    fn context_window_tokens_uses_conservative_provider_defaults() {
        let window_for = |provider: &str| {
            MintConfig {
                ai_provider: provider.into(),
                ..MintConfig::default()
            }
            .context_window_tokens()
        };
        assert_eq!(window_for("anthropic"), 200_000);
        assert_eq!(window_for("gemini"), 1_000_000);
        // Default openai_model is a GPT-5 family model.
        assert_eq!(window_for("openai"), 400_000);
        assert_eq!(window_for("deepseek"), 128_000);
        assert_eq!(window_for("ollama"), 32_768); // default ollama_num_ctx
        assert_eq!(window_for("local_openai"), 32_768); // default local_openai_num_ctx
        assert_eq!(window_for("huggingface"), 128_000);
        assert_eq!(window_for("openrouter"), 128_000); // default openrouter_num_ctx
        assert_eq!(window_for("custom:some-endpoint"), 128_000);
    }

    #[test]
    fn context_window_tokens_is_200k_for_every_anthropic_model() {
        for model in ["claude-sonnet-5", "claude-opus-5", "claude-haiku-4-5"] {
            let config = MintConfig {
                ai_provider: "anthropic".into(),
                anthropic_model: model.into(),
                ..MintConfig::default()
            };
            assert_eq!(config.context_window_tokens(), 200_000, "for {model}");
        }
    }

    #[test]
    fn context_window_tokens_tracks_configured_local_windows() {
        assert_eq!(
            MintConfig {
                ai_provider: "ollama".into(),
                ollama_num_ctx: 131_072,
                ..MintConfig::default()
            }
            .context_window_tokens(),
            131_072
        );
        assert_eq!(
            MintConfig {
                ai_provider: "openrouter".into(),
                openrouter_num_ctx: 1_000_000,
                ..MintConfig::default()
            }
            .context_window_tokens(),
            1_000_000
        );
        assert_eq!(
            MintConfig {
                ai_provider: "local_openai".into(),
                local_openai_num_ctx: 8_192,
                ..MintConfig::default()
            }
            .context_window_tokens(),
            8_192
        );
    }

    #[test]
    fn context_window_tokens_keys_off_the_openai_model_string() {
        let window_for = |model: &str| {
            MintConfig {
                ai_provider: "openai".into(),
                openai_model: model.into(),
                ..MintConfig::default()
            }
            .context_window_tokens()
        };
        assert_eq!(window_for("gpt-4.1-mini"), 1_000_000);
        assert_eq!(window_for("gpt-5.6-luna"), 400_000);
        assert_eq!(window_for("o3-pro"), 200_000);
        assert_eq!(window_for("o4-mini"), 200_000);
        assert_eq!(window_for("gpt-4o"), 128_000);
    }

    #[test]
    fn tool_calling_mode_is_native_for_first_class_providers() {
        for provider in ["anthropic", "gemini", "openai", "openrouter", "deepseek"] {
            let config = MintConfig {
                ai_provider: provider.into(),
                ..MintConfig::default()
            };
            assert_eq!(
                config.tool_calling_mode(),
                ToolCallingMode::Native,
                "{provider}"
            );
        }
    }

    #[test]
    fn tool_calling_mode_gates_ollama_by_model_allowlist() {
        let allowed = MintConfig {
            ai_provider: "ollama".into(),
            ollama_model: "qwen2.5:14b".into(),
            ..MintConfig::default()
        };
        assert_eq!(allowed.tool_calling_mode(), ToolCallingMode::Native);

        let unlisted = MintConfig {
            ai_provider: "ollama".into(),
            ollama_model: "gemma2:9b".into(),
            ..MintConfig::default()
        };
        assert_eq!(unlisted.tool_calling_mode(), ToolCallingMode::JsonPrompt);
    }

    #[test]
    fn force_json_prompt_mode_overrides_native_providers() {
        let mut config = MintConfig {
            ai_provider: "anthropic".into(),
            ..MintConfig::default()
        };
        config
            .extra
            .insert("forceJsonPromptMode".into(), serde_json::json!(true));
        assert_eq!(config.tool_calling_mode(), ToolCallingMode::JsonPrompt);
    }

    #[test]
    fn tool_calling_mode_falls_back_to_json_prompt_for_cli_auth() {
        let mut config = MintConfig {
            ai_provider: "openai".into(),
            openai_auth_method: "cli".into(),
            ..MintConfig::default()
        };
        assert_eq!(config.tool_calling_mode(), ToolCallingMode::JsonPrompt);

        config.openai_auth_method = "api_key".into();
        assert_eq!(config.tool_calling_mode(), ToolCallingMode::Native);

        config.ai_provider = "gemini".into();
        config.gemini_auth_method = "cli".into();
        assert_eq!(config.tool_calling_mode(), ToolCallingMode::JsonPrompt);

        config.gemini_auth_method = "oauth".into();
        assert_eq!(config.tool_calling_mode(), ToolCallingMode::Native);

        config.ai_provider = "anthropic".into();
        config.anthropic_auth_method = "cli".into();
        assert_eq!(config.tool_calling_mode(), ToolCallingMode::JsonPrompt);
    }

    #[test]
    fn default_config_always_exposes_ollama() {
        let cfg = MintConfig::default();
        let mut expected = Vec::new();
        if crate::provider_auth::provider_is_configured(&cfg, "opencode") {
            expected.push("opencode".to_owned());
        }
        expected.push("ollama".to_owned());
        assert_eq!(cfg.available_providers(), expected);
    }

    #[test]
    fn configured_providers_are_reported_before_ollama() {
        let config = MintConfig {
            api_key: "gemini-secret".into(),
            openai_api_key: "openai-secret".into(),
            openrouter_api_key: "openrouter-secret".into(),
            deepseek_api_key: "deepseek-secret".into(),
            local_api_base_url: "http://localhost:1234/v1".into(),
            ..MintConfig::default()
        };
        let mut expected = vec![
            "openai".to_owned(),
            "openrouter".to_owned(),
            "deepseek".to_owned(),
            "gemini".to_owned(),
            "local_openai".to_owned(),
        ];
        if crate::provider_auth::provider_is_configured(&config, "opencode") {
            expected.push("opencode".to_owned());
        }
        expected.push("ollama".to_owned());
        assert_eq!(config.available_providers(), expected);
    }

    #[test]
    fn opencode_config_active_model_thinking_and_tool_mode() {
        let mut config = MintConfig::default();
        config.ai_provider = "opencode".into();
        assert_eq!(config.active_model(), "");
        assert_eq!(config.tool_calling_mode(), ToolCallingMode::JsonPrompt);
        assert!(config.is_thinking_supported());
        assert_eq!(config.context_window_tokens(), 128_000);

        config.set_model_for_provider("opencode", "anthropic/claude-sonnet-4-5");
        assert_eq!(config.active_model(), "anthropic/claude-sonnet-4-5");
        assert_eq!(config.context_window_tokens(), 200_000);

        config.set_model_for_provider("opencode", "google/gemini-2.5-pro");
        assert_eq!(config.context_window_tokens(), 1_000_000);

        config.opencode_auth_method = "api_key".into();
        config.opencode_model.clear();
        assert_eq!(config.active_model(), "big-pickle");
        assert_eq!(config.tool_calling_mode(), ToolCallingMode::Native);
    }

    #[test]
    fn config_round_trips_through_json() {
        let expected = MintConfig {
            ai_provider: "ollama".into(),
            ..MintConfig::default()
        };
        let json = serde_json::to_string(&expected).unwrap();
        let actual: MintConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn custom_provider_logo_survives_config_round_trip() {
        let logo = "data:image/png;base64,aGVsbG8=";
        let mut value = serde_json::to_value(MintConfig::default()).unwrap();
        value["customProviders"] = serde_json::json!([{
            "id": "test-provider",
            "displayName": "Test Provider",
            "baseUrl": "https://example.test/v1",
            "apiKey": "",
            "models": [],
            "headers": [],
            "logoDataUrl": logo,
        }]);

        let parsed: MintConfig = serde_json::from_value(value).unwrap();
        let round_tripped = serde_json::to_value(parsed).unwrap();

        assert_eq!(round_tripped["customProviders"][0]["logoDataUrl"], logo);
    }

    #[test]
    fn config_preserves_fields_that_have_not_migrated_yet() {
        let config: MintConfig =
            serde_json::from_str(r#"{"aiProvider":"gemini","pluginGmailEnabled":true}"#).unwrap();
        let json = serde_json::to_value(config).unwrap();
        assert_eq!(json["pluginGmailEnabled"], true);
    }

    #[test]
    fn default_config_includes_native_runtime_flags() {
        let config = MintConfig::default();
        assert_eq!(config.extra["enableHeadlessTaskQueue"], false);
        assert_eq!(config.extra["ttsProvider"], "google");
        assert_eq!(config.extra["lineWebhookPort"], 3000);
        assert_eq!(
            config.extra["allowedShellModes"],
            serde_json::json!(["readOnly", "test", "mutating", "network"])
        );
        assert_eq!(config.extra["allowedMcpTools"], serde_json::json!({}));
    }

    #[test]
    fn test_gitkraken_auto_detection() {
        let path = std::env::temp_dir().join("mint-test-config.json");
        let _ = std::fs::remove_file(&path);

        let initial_config = MintConfig::default();
        save_config_to(&path, &initial_config).unwrap();

        let loaded = load_config_from(&path).unwrap();
        assert!(!loaded.theme.is_empty());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn custom_provider_round_trips() {
        let config = MintConfig {
            custom_providers: vec![CustomProvider {
                id: "myprovider".into(),
                display_name: "My Provider".into(),
                logo_data_url: None,
                base_url: "http://localhost:20128/v1".into(),
                api_key: "sk-abc".into(),
                models: vec![CustomProviderModel {
                    model_id: "llama-3.1-8b".into(),
                    display_name: "Llama 3.1 8B".into(),
                }],
                headers: vec![CustomProviderHeader {
                    name: "X-Custom".into(),
                    value: "test".into(),
                }],
            }],
            ..MintConfig::default()
        };
        let json = serde_json::to_string(&config).unwrap();
        let restored: MintConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, config);
    }

    #[test]
    fn custom_provider_appears_in_available_providers() {
        let config = MintConfig {
            custom_providers: vec![CustomProvider {
                id: "myprovider".into(),
                base_url: "http://localhost:20128/v1".into(),
                ..CustomProvider::default()
            }],
            ..MintConfig::default()
        };
        assert!(
            config
                .available_providers()
                .contains(&"custom:myprovider".to_owned())
        );
    }

    #[test]
    fn custom_provider_without_base_url_excluded() {
        let config = MintConfig {
            custom_providers: vec![CustomProvider {
                id: "empty".into(),
                base_url: "".into(),
                ..CustomProvider::default()
            }],
            ..MintConfig::default()
        };
        assert!(
            !config
                .available_providers()
                .contains(&"custom:empty".to_owned())
        );
    }

    #[test]
    fn active_model_resolves_first_custom_model() {
        let config = MintConfig {
            ai_provider: "custom:myprovider".into(),
            custom_providers: vec![CustomProvider {
                id: "myprovider".into(),
                base_url: "http://localhost:20128/v1".into(),
                models: vec![CustomProviderModel {
                    model_id: "llama-3.1-8b".into(),
                    display_name: String::new(),
                }],
                ..CustomProvider::default()
            }],
            ..MintConfig::default()
        };
        assert_eq!(config.active_model(), "llama-3.1-8b");
    }

    #[test]
    fn resolve_custom_provider_returns_none_for_unknown() {
        let config = MintConfig::default();
        assert!(
            config
                .resolve_custom_provider("custom:nonexistent")
                .is_none()
        );
    }

    #[test]
    fn resolve_custom_provider_strips_prefix() {
        let config = MintConfig {
            custom_providers: vec![CustomProvider {
                id: "myp".into(),
                ..CustomProvider::default()
            }],
            ..MintConfig::default()
        };
        assert!(config.resolve_custom_provider("custom:myp").is_some());
        // Also works without prefix
        assert!(config.resolve_custom_provider("myp").is_some());
    }

    #[test]
    fn resolved_temperature_smart_defaults_and_override() {
        let mut config = MintConfig {
            ai_provider: "deepseek".into(),
            deepseek_model: "deepseek-chat".into(),
            ..MintConfig::default()
        };
        // Smart default for DeepSeek is 0.6
        assert_eq!(config.resolved_temperature(), 0.6);

        // Smart default for Claude/OpenAI is 0.2
        config.ai_provider = "anthropic".into();
        assert_eq!(config.resolved_temperature(), 0.2);

        // OpenRouter or other provider running deepseek model gets 0.6
        config.ai_provider = "openrouter".into();
        config.openrouter_model = "deepseek/deepseek-r1".into();
        assert_eq!(config.resolved_temperature(), 0.6);

        // QwQ reasoning model gets 0.6
        config.ai_provider = "ollama".into();
        config.ollama_model = "qwq:32b".into();
        assert_eq!(config.resolved_temperature(), 0.6);

        // Thinking fine-tunes get 0.6
        config.ai_provider = "openai".into();
        config.openai_model = "gpt-5.5-thinking".into();
        assert_eq!(config.resolved_temperature(), 0.6);

        // Codestral gets 0.1
        config.ai_provider = "huggingface".into();
        config.hf_model = "mistralai/Codestral-22B-v0.1".into();
        assert_eq!(config.resolved_temperature(), 0.1);

        // Standard Qwen Coder gets 0.2
        config.ai_provider = "huggingface".into();
        config.hf_model = "Qwen/Qwen2.5-Coder-32B-Instruct".into();
        assert_eq!(config.resolved_temperature(), 0.2);

        // Explicit temperature overrides smart default
        config.temperature = Some(0.85);
        assert_eq!(config.resolved_temperature(), 0.85);

        // Out-of-range values get clamped
        config.temperature = Some(3.5);
        assert_eq!(config.resolved_temperature(), 2.0);
        config.temperature = Some(-0.5);
        assert_eq!(config.resolved_temperature(), 0.0);

        // Temperature support checks for reasoning models
        config.temperature = None;
        config.ai_provider = "openai".into();
        config.openai_model = "o1-preview".into();
        assert!(!config.is_temperature_supported());

        config.openai_model = "o3-mini".into();
        assert!(!config.is_temperature_supported());

        config.openai_model = "gpt-4o".into();
        assert!(config.is_temperature_supported());

        // Per-model temperature overrides take precedence over global and smart defaults
        config.set_model_temperature("deepseek-chat", Some(0.65));
        config.set_model_temperature("claude-sonnet-5", Some(0.15));

        // When active model is deepseek-chat, resolved is 0.65
        config.ai_provider = "deepseek".into();
        config.deepseek_model = "deepseek-chat".into();
        assert_eq!(config.resolved_temperature(), 0.65);

        // When active model is deepseek-reasoner (not overridden), resolved falls back to smart default 0.6
        config.deepseek_model = "deepseek-reasoner".into();
        assert_eq!(config.resolved_temperature(), 0.6);

        // When active model is claude-sonnet-5, resolved is 0.15
        config.ai_provider = "anthropic".into();
        config.anthropic_model = "claude-sonnet-5".into();
        assert_eq!(config.resolved_temperature(), 0.15);

        // Resetting model temperature restores smart default
        config.set_model_temperature("deepseek-chat", None);
        config.ai_provider = "deepseek".into();
        config.deepseek_model = "deepseek-chat".into();
        assert_eq!(config.resolved_temperature(), 0.6);
    }

    #[test]
    fn test_thinking_configuration_and_resolution() {
        let mut config = MintConfig::default();

        // All text/chat models support thinking (via native API or prompt fallback)
        assert!(MintConfig::is_thinking_supported_for_model(
            "anthropic",
            "claude-3-7-sonnet"
        ));
        assert!(MintConfig::is_thinking_supported_for_model(
            "gemini",
            "gemini-2.5-pro"
        ));
        assert!(MintConfig::is_thinking_supported_for_model(
            "gemini",
            "gemini-3-flash-preview"
        ));
        assert!(MintConfig::is_thinking_supported_for_model(
            "openai", "o3-mini"
        ));
        assert!(MintConfig::is_thinking_supported_for_model(
            "deepseek",
            "deepseek-reasoner"
        ));
        assert!(MintConfig::is_thinking_supported_for_model(
            "deepseek",
            "deepseek-flash"
        ));
        assert!(MintConfig::is_thinking_supported_for_model(
            "deepseek",
            "deepseek-v4-pro"
        ));
        assert!(MintConfig::is_thinking_supported_for_model(
            "openai", "gpt-4o"
        ));
        assert!(MintConfig::is_thinking_supported_for_model(
            "anthropic",
            "claude-3-5-haiku"
        ));

        // Non-text models (image / audio / embedding) do NOT support thinking
        assert!(!MintConfig::is_thinking_supported_for_model(
            "gemini",
            "nano-banana-pro-preview"
        ));
        assert!(!MintConfig::is_thinking_supported_for_model(
            "gemini",
            "gemini-nano-banana-2.1"
        ));
        assert!(!MintConfig::is_thinking_supported_for_model(
            "gemini",
            "imagen-3.0-generate-002"
        ));
        assert!(!MintConfig::is_thinking_supported_for_model(
            "openai",
            "text-embedding-3-small"
        ));

        // Native thinking API detection
        assert!(MintConfig::has_native_thinking_api(
            "deepseek",
            "deepseek-flash"
        ));
        assert!(MintConfig::has_native_thinking_api(
            "deepseek",
            "deepseek-v4-pro"
        ));
        assert!(!MintConfig::has_native_thinking_api(
            "deepseek",
            "deepseek-chat"
        ));
        assert!(MintConfig::has_native_thinking_api(
            "gemini",
            "gemini-3-flash-preview"
        ));
        assert!(!MintConfig::has_native_thinking_api("openai", "gpt-4o"));

        // Global default resolution for native thinking model
        config.ai_provider = "anthropic".into();
        config.anthropic_model = "claude-3-7-sonnet".into();
        let (enabled, effort) = config.resolved_thinking();
        assert!(enabled);
        assert_eq!(effort, "medium");

        // Per-model override
        config.set_model_thinking("claude-3-7-sonnet", true, "high");
        let (enabled, effort) = config.resolved_thinking();
        assert!(enabled);
        assert_eq!(effort, "high");

        // Turning thinking off for model
        config.set_model_thinking("claude-3-7-sonnet", false, "high");
        let (enabled, _) = config.resolved_thinking();
        assert!(!enabled);

        // Standard chat model without native thinking API defaults to false until toggled on
        config.ai_provider = "openai".into();
        config.openai_model = "gpt-4o".into();
        let (enabled, _) = config.resolved_thinking();
        assert!(!enabled);
        // Once user toggles it on, it enables thinking (via prompt fallback)
        config.set_model_thinking("gpt-4o", true, "high");
        let (enabled, effort) = config.resolved_thinking();
        assert!(enabled);
        assert_eq!(effort, "high");

        // Non-text model always resolves enabled to false even if overridden
        config.ai_provider = "gemini".into();
        config.gemini_model = "nano-banana-pro-preview".into();
        config.set_model_thinking("nano-banana-pro-preview", true, "high");
        let (enabled, _) = config.resolved_thinking();
        assert!(!enabled);
    }

    #[test]
    fn test_agent_max_steps_config_and_clamping() {
        let mut config = MintConfig::default();
        assert_eq!(config.agent_max_steps, DEFAULT_AGENT_MAX_STEPS);
        assert_eq!(config.resolved_agent_max_steps(), 40);

        // Clamping to min 10
        config.agent_max_steps = 3;
        assert_eq!(config.resolved_agent_max_steps(), 10);

        // Clamping to max 200
        config.agent_max_steps = 500;
        assert_eq!(config.resolved_agent_max_steps(), 200);

        // Zero defaults to 40
        config.agent_max_steps = 0;
        assert_eq!(config.resolved_agent_max_steps(), 40);

        // Custom in-range value
        config.agent_max_steps = 75;
        assert_eq!(config.resolved_agent_max_steps(), 75);

        // Deserialization with camelCase agentMaxSteps
        let json_str = r#"{"agentMaxSteps": 60}"#;
        let deserialized: MintConfig = serde_json::from_str(json_str).unwrap();
        assert_eq!(deserialized.agent_max_steps, 60);
        assert_eq!(deserialized.resolved_agent_max_steps(), 60);
    }
}
