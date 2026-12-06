//! UI-agnostic slash-command engine, shared by the CLI
//! (`crates/mint-cli/src/interactive/slash_commands.rs`), the web API server
//! (`crate::api_server::routes::slash`), and the desktop Tauri host
//! (`src-tauri/src/commands/conversation.rs::run_slash_command`).
//!
//! `execute` is a pure function of its `input` string plus the `MintConfig` it
//! is handed: it mutates the config in place for config commands and reports
//! what it changed through `SlashEffect`s, but never persists — the caller
//! writes `save_config` and refreshes its own UI. Interactive commands return a
//! `NeedsChoice` descriptor; the caller renders its own picker and re-invokes
//! `execute` with the chosen value appended to `input`. No engine-side session
//! state.
//!
//! Rollout is incremental: commands not yet migrated (and every CLI-only one)
//! return `NotHandled`, and each surface keeps its previous per-command path as
//! a fallback.

use crate::MintConfig;
use std::path::PathBuf;
mod mods;

/// The instruction `/init` hands to the code agent (via
/// [`SlashResponse::ForwardToAgent`]). Mirrors Claude Code's `/init`, but
/// targets `AGENTS.md` — the file every Mint surface already loads as
/// workspace rules (see `skills::load_agent_rules_file`).
pub const INIT_AGENTS_MD_PROMPT: &str = "\
Analyze this codebase and create an AGENTS.md file at the workspace root (or update it if one already exists).

AGENTS.md is loaded into every future Mint Agent session for this project, so it must give a fresh agent the context it needs without re-reading the whole tree.

Include:
- The exact build, run, lint, and test commands this repo uses.
- The high-level architecture — the big picture that only becomes clear after reading several files: the main components/crates/packages and how they fit together, key data flows, and where the entry points are.
- Project-specific conventions a contributor must follow (naming, layout, patterns) that aren't obvious from a single file.
- Non-obvious gotchas, constraints, or \"don't do X\" rules.

Rules:
- If AGENTS.md, .cursorrules, .github/copilot-instructions.md, or a similar rules file already exists, fold its still-relevant content in rather than discarding it.
- Be concise — bullet points over prose. Skip anything obvious from reading one file, and don't invent conventions that aren't actually in the code.
- Write only the file, then briefly confirm what you wrote.";

pub mod catalog;
mod commands_auth;
mod commands_integrations;
mod commands_model;
mod commands_session;
pub mod model_fetcher;
pub mod models;
mod render;
#[cfg(test)]
mod tests;

use commands_integrations::{
    cmd_browser, cmd_cron, cmd_link, cmd_mcp, cmd_memory, cmd_plugin, cmd_remember, cmd_subagent,
};
use commands_model::{
    cmd_extra_provider, cmd_image_models_async, cmd_image_provider_async, cmd_models,
    cmd_models_async, cmd_multi_agent_status, cmd_steps, cmd_temperature, cmd_temperature_async,
    cmd_thinking, cmd_video_models_async, cmd_video_models_sync, cmd_video_provider_async,
};
use commands_session::{
    cmd_bool_toggle, cmd_cd, cmd_help, cmd_plan, cmd_rewind, cmd_stats, cmd_workspace_history,
    needs_on_off, parse_on_off,
};

#[derive(serde::Deserialize)]
pub struct SlashRequest {
    pub input: String,
    #[serde(default)]
    pub chat_id: Option<String>,
    /// Active workspace directory; defaults to the process cwd.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Calling surface: `"cli"`, `"web"`, or `"desktop"`. Only affects which
    /// commands `/help` lists; defaults to `"cli"`.
    #[serde(default)]
    pub surface: Option<String>,
}

impl SlashRequest {
    fn workspace(&self) -> PathBuf {
        self.cwd
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
    }

    fn is_cli(&self) -> bool {
        self.surface.as_deref().unwrap_or("cli") == "cli"
    }
}

#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlashResponse {
    /// Nothing more to do; show this Markdown (may be empty).
    Message { markdown: String },
    /// Like `Message`, plus side effects the caller must react to (persist
    /// config, clear history, refresh status).
    Applied {
        markdown: String,
        effects: Vec<SlashEffect>,
    },
    /// The caller must collect a choice and re-invoke `execute` with
    /// `format!("{command} {value}")`.
    NeedsChoice {
        command: String,
        title: String,
        options: Vec<SlashChoice>,
    },
    /// Hand this string to the agent loop. `agent_mode` asks the GUI to switch
    /// into code-agent mode first (the CLI always runs forwarded input through
    /// the code agent regardless). `plan_mode` enables plan investigation mode.
    ForwardToAgent {
        prompt: String,
        agent_mode: bool,
        #[serde(default)]
        plan_mode: bool,
    },
    /// GUI: switch to this view. CLI: print `markdown` as a hint.
    Navigate {
        target: SlashNavTarget,
        markdown: String,
    },
    /// CLI only — leave the interactive loop.
    Exit,
    /// Not a slash command this engine handles (yet); the caller falls back.
    NotHandled,
}

#[derive(serde::Serialize)]
pub struct SlashChoice {
    pub label: String,
    pub value: String,
}

#[derive(serde::Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SlashEffect {
    /// `config` was mutated in place — caller must `save_config`.
    ConfigChanged,
    /// Active provider/model changed (also implies `ConfigChanged`).
    ProviderChanged {
        display: String,
    },
    /// `/cd` resolved to a new workspace.
    WorkspaceChanged {
        path: String,
    },
    WorkspaceFilesChanged,
    /// `/clear` — caller wipes the current conversation.
    HistoryCleared,
    FastModeChanged {
        enabled: bool,
    },
    MultiAgentChanged {
        enabled: bool,
    },
    PlanModeChanged {
        enabled: bool,
    },
    ThinkingChanged {
        enabled: bool,
        effort: String,
    },
}

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SlashNavTarget {
    Cron,
    LinkedFolders,
    Skills,
    Plugins,
    Mcp,
    Veo,
}

pub(super) fn message(md: impl Into<String>) -> SlashResponse {
    SlashResponse::Message {
        markdown: md.into(),
    }
}

pub(super) fn error(msg: impl std::fmt::Display) -> SlashResponse {
    SlashResponse::Message {
        markdown: format!("⚠️ {msg}"),
    }
}

/// Split `"/token rest..."` into `("/token" lowercased, "rest" trimmed)`.
pub(super) fn split_input(input: &str) -> Option<(String, &str)> {
    let trimmed = input.trim();
    if !trimmed.starts_with('/') {
        return None;
    }
    match trimmed.split_once(char::is_whitespace) {
        Some((tok, rest)) => Some((tok.to_ascii_lowercase(), rest.trim())),
        None => Some((trimmed.to_ascii_lowercase(), "")),
    }
}

/// Split `"sub args..."` into `("sub" lowercased, "args" trimmed)`.
pub(super) fn split_sub(rest: &str) -> (String, &str) {
    match rest.split_once(char::is_whitespace) {
        Some((s, a)) => (s.to_ascii_lowercase(), a.trim()),
        None => (rest.to_ascii_lowercase(), ""),
    }
}

pub fn execute(req: &SlashRequest, config: &mut MintConfig) -> SlashResponse {
    let Some((token, rest)) = split_input(&req.input) else {
        return SlashResponse::NotHandled;
    };

    if token == "/mods" || token.starts_with("/mods:") {
        let Some(chat) = req.chat_id.as_deref().filter(|s| !s.is_empty()) else {
            return error("Mods require an explicit chat ID");
        };
        let root = req.workspace();
        if let Err(e) = crate::assert_path_capability(&root, crate::Capability::Read, config) {
            return error(e.to_string());
        }
        if token == "/mods" {
            if let Some(response) = mods::picker(&root, chat, rest) {
                return response.unwrap_or_else(error);
            }
        }
        return match crate::mods::slash(&root, chat, &req.input) {
            Ok(text) => message(text),
            Err(e) => error(e),
        };
    }
    match token.as_str() {
        "/mint-web" => match crate::system::mint_web::command(&req.workspace(), rest, req.chat_id.as_deref(), None, config) { Ok(text) => message(text), Err(err) => error(err) },
        "/shells" if !req.is_cli() => match crate::bg_shell::shells_command(rest, &req.workspace(), &None, config) {
            Ok(text) => message(text), Err(err) => error(err.to_string()),
        },
        "/preview" => match crate::system::html_preview::command(&req.workspace(), rest, None, config) { Ok(text) => message(text), Err(err) => error(err) },
        "/help" => cmd_help(req.is_cli()),
        "/init" => SlashResponse::ForwardToAgent {
            prompt: INIT_AGENTS_MD_PROMPT.to_string(),
            agent_mode: true,
            plan_mode: false,
        },
        "/release-notes"
        | "/release_notes"
        | "/release-note"
        | "/release_note"
        | "/releasenotes"
        | "/releasenote" => message(crate::release_notes::text()),
        "/clear" => SlashResponse::Applied {
            markdown: "🧹 Conversation history cleared.".into(),
            effects: vec![SlashEffect::HistoryCleared],
        },
        "/thought" => SlashResponse::Applied {
            markdown: "Thought process can be viewed in the collapsible **Thinking** accordion on Desktop & Web, or by pressing `Ctrl+T` / running `/thought` in the CLI.".into(),
            effects: vec![],
        },

        "/autoskill" => cmd_bool_toggle(
            rest,
            "/autoskill",
            "Skill Suggestions (approval required to save)",
            config.auto_skill_writing,
            |cfg, v| cfg.auto_skill_writing = v,
            config,
        ),
        "/autorecall" => cmd_bool_toggle(
            rest,
            "/autorecall",
            "Memory Recall",
            config.memory_recall,
            |cfg, v| cfg.memory_recall = v,
            config,
        ),
        "/autofacts" => cmd_bool_toggle(
            rest,
            "/autofacts",
            "Auto Fact Extraction",
            config.auto_fact_extraction,
            |cfg, v| cfg.auto_fact_extraction = v,
            config,
        ),
        "/factrecall" => cmd_bool_toggle(
            rest,
            "/factrecall",
            "Semantic Fact Recall",
            config.semantic_fact_recall,
            |cfg, v| cfg.semantic_fact_recall = v,
            config,
        ),
        "/multi-agent" => {
            let current = config.enable_agent_collaboration;
            match parse_on_off(rest) {
                None if rest.is_empty() => cmd_multi_agent_status(config),
                None => error("Usage: /multi-agent [on|off]"),
                Some(v) => {
                    config.enable_agent_collaboration = v;
                    SlashResponse::Applied {
                        markdown: format!(
                            "🤖 Multi-Agent Collaboration **{}**{}.",
                            if v { "ON" } else { "OFF" },
                            if v == current { " (unchanged)" } else { "" }
                        ),
                        effects: vec![
                            SlashEffect::ConfigChanged,
                            SlashEffect::MultiAgentChanged { enabled: v },
                        ],
                    }
                }
            }
        }
        "/rewind" => cmd_rewind(req, rest),
        "/history" | "/undo" => {
            if !rest.trim().is_empty() { error(format!("Usage: {token}")) }
            else { cmd_workspace_history(req, token == "/undo", config) }
        }
        "/fast" => match parse_on_off(rest) {
            None if rest.is_empty() => needs_on_off("/fast", "Fast Mode (hide thinking)"),
            None => error("Usage: /fast [on|off]"),
            Some(v) => {
                config
                    .extra
                    .insert("fastMode".into(), serde_json::Value::Bool(v));
                SlashResponse::Applied {
                    markdown: format!("⚡ Fast Mode **{}**.", if v { "ON" } else { "OFF" }),
                    effects: vec![
                        SlashEffect::ConfigChanged,
                        SlashEffect::FastModeChanged { enabled: v },
                    ],
                }
            }
        },

        "/models" => cmd_models(rest, config),
        "/thinking" | "/think" => cmd_thinking(rest, config),
        "/temperature" | "/temp" => cmd_temperature(rest, config),
        "/steps" | "/max-steps" => cmd_steps(rest, config),
        "/browser" => cmd_browser(rest, config),
        // `/searchProvider` is a documented camelCase alias (see UNDOCUMENTED_ALIASES).
        "/search-provider" | "/searchprovider" => cmd_extra_provider(
            "/search-provider",
            rest,
            "searchProvider",
            "web search",
            &["google", "brave", "searxng"],
            config,
        ),
        "/video-provider" => cmd_extra_provider(
            "/video-provider",
            rest,
            "videoGenProvider",
            "video generation",
            &["veo"],
            config,
        ),
        "/video-models" | "/videomodels" => cmd_video_models_sync(rest, config),
        "/image-provider" => {
            if rest.is_empty() {
                return message(
                    "🎨 **Image providers:** nanobanana, dalle, stability, ideogram, replicate.\nUsage: `/image-provider <name>`",
                );
            }
            config.image_gen_provider = rest.to_string();
            SlashResponse::Applied {
                markdown: format!("🎨 Default image provider set to `{rest}`."),
                effects: vec![SlashEffect::ConfigChanged],
            }
        }

        "/cron" => cmd_cron(rest, &req.workspace()),
        "/link" => cmd_link(rest),
        "/subagent" => cmd_subagent(rest, &req.workspace()),
        "/mcp" => cmd_mcp(rest, config),

        "/cd" => cmd_cd(rest),
        "/stats" => cmd_stats(config, &req.workspace()),
        "/memory" => cmd_memory(rest),
        "/remember" => cmd_remember(rest, &req.workspace()),
        "/plugins" | "/plugin" => {
            if rest.is_empty() {
                SlashResponse::Navigate {
                    target: SlashNavTarget::Plugins,
                    markdown: "🔌 Opened Plugins.".into(),
                }
            } else {
                cmd_plugin(rest, config)
            }
        }
        "/skill" | "/learn" => SlashResponse::Navigate {
            target: SlashNavTarget::Skills,
            markdown: "📚 Opened Skills — import there or drop files in `.agents/skills/`.".into(),
        },
        "/plan" => cmd_plan(req, rest),
        "/code" => {
            if rest.is_empty() {
                error("Usage: /code <task>")
            } else {
                SlashResponse::ForwardToAgent {
                    prompt: rest.to_string(),
                    agent_mode: true,
                    plan_mode: false,
                }
            }
        }
        "/generate-image" | "/gen-image" => {
            if rest.is_empty() {
                error(format!("Usage: `{token} <prompt>`"))
            } else {
                SlashResponse::ForwardToAgent {
                    prompt: format!("Generate an image of {rest}"),
                    agent_mode: false,
                    plan_mode: false,
                }
            }
        }
        "/edit-image" => {
            if rest.is_empty() {
                error("Usage: /edit-image <instruction> (attach an image first)")
            } else {
                SlashResponse::ForwardToAgent {
                    prompt: format!("Edit the attached image: {rest}"),
                    agent_mode: false,
                    plan_mode: false,
                }
            }
        }

        // Not migrated yet, or CLI-only — caller falls back.
        _ => SlashResponse::NotHandled,
    }
}

/// Asynchronous variant of [`execute`] that fetches live data from APIs
/// (such as provider model lists for `/models`) before falling back to static presets.
pub async fn execute_async(req: &SlashRequest, config: &mut MintConfig) -> SlashResponse {
    let raw = req.input.trim();
    if !raw.starts_with('/') {
        return error("Not a slash command (must begin with '/')");
    }

    let (cmd, rest) = match raw.split_once([' ', '\t']) {
        Some((c, r)) => (c, r.trim_start()),
        None => (raw, ""),
    };

    if cmd == "/auth" {
        return commands_auth::cmd_auth_async(rest, config).await;
    }
    if cmd == "/usage" {
        return commands_auth::cmd_usage_async(rest, config).await;
    }
    if cmd == "/models" {
        return cmd_models_async(rest, config).await;
    }
    if cmd == "/temperature" || cmd == "/temp" {
        return cmd_temperature_async(rest, config).await;
    }
    if cmd == "/image-provider" {
        return cmd_image_provider_async(rest, config).await;
    }
    if cmd == "/image-models" {
        return cmd_image_models_async(rest, config).await;
    }
    if cmd == "/video-provider" {
        return cmd_video_provider_async(rest, config).await;
    }
    if cmd == "/video-models" || cmd == "/videomodels" {
        return cmd_video_models_async(rest, config).await;
    }

    execute(req, config)
}
