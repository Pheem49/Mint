use super::persona;
use crate::MintConfig;

pub(crate) const PLAN_MODE_ALLOWED_ACTIONS: &[&str] = &[
    "list_files",
    "read_file",
    "search_code",
    "symbols",
    "find_definition",
    "find_references",
    "run_typecheck",
    "repo_map",
    "semantic_index",
    "semantic_search",
    "knowledge_search",
    "web_search",
    "image_search",
    "weather",
    "stock",
    "calculation",
    "memory_recall",
    "mod_help",
    "mod_list",
    "mod_validate",
    "git_status",
    "git_diff",
    "git_log",
    "git_branch",
    "create_plan",
    "update_plan",
    "request_user_approval",
    "ask_user",
    "detect_project",
    "list_tests",
    "read_diagnostics",
    "view_image",
    "video_filmstrip",
    "video_waveform",
    "note_write",
    "mcp_list_tools",
    "run_shell",
    // Read-only poll of a background job's buffered output; the run_shell
    // call that started it is still gated to read-only commands above.
    "shell_output",
    "read_terminal",
    // Cosmetic/non-mutating — no reason to block it during read-only
    // plan-mode investigation.
    "avatar_signal",
    "dispatch_agents",
    "dispatch_subagent",
    "manage_subagent",
];

const READ_TERMINAL_FORMAT: &str = "- read_terminal: {\"terminal_id\":\"optional, defaults to the one used last\",\"limit\":200} (look at a terminal the user has open beside this chat, instead of asking them to paste its output)";

const RUNNABLE_COMMANDS_RULE: &str = "Commands for the user to run themselves: put each in its own ```bash block, without a `$` prompt or sample output. The app gives such a block a Run button that types it into the user's terminal. Never say you ran it; only the user can press it.";

/// The full set of coding-agent actions before plan-mode/disabled-tools/browser
/// filtering is applied. Shared by both the legacy JSON-prompt system prompt
/// (below) and the native tool-calling catalog (`prompts::tool_catalog`) so the
/// two paths can never drift on which actions exist.
pub(crate) fn base_allowed_actions() -> Vec<&'static str> {
    vec![
        "list_files",
        "read_file",
        "search_code",
        "symbols",
        "find_definition",
        "find_references",
        "repo_map",
        "semantic_index",
        "semantic_search",
        "knowledge_search",
        "web_search",
        "image_search",
        "weather",
        "stock",
        "calculation",
        "memory_recall",
        "memory_write",
        "mod_help",
        "mod_list",
        "mod_validate",
        "mod_publish",
        "git_status",
        "git_diff",
        "git_log",
        "git_branch",
        "create_plan",
        "update_plan",
        "request_user_approval",
        "ask_user",
        "detect_project",
        "list_tests",
        "read_diagnostics",
        "view_image",
        "note_write",
        "mcp_tool",
        "mcp_list_tools",
        "run_shell",
        "verify",
        "run_tests",
        "run_typecheck",
        "run_linter",
        "apply_patch",
        "write_file",
        "video_trim",
        "video_remove_silence",
        "video_resize",
        "video_merge",
        "video_export",
        "video_extract_audio",
        "video_filmstrip",
        "video_waveform",
        "speech_transcribe",
        "subtitle_generate",
        "subtitle_translate",
        "subtitle_burn",
        "timeline_reorder",
        "effect_zoom_on_speaker",
        "audio_duck_music",
        "make_shorts",
        "generate_image",
        "generate_video",
    ]
}

/// Execution regime for [`build_system_prompt`], derived internally from
/// `(config, native)` so callers keep a compact interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PromptMode {
    /// Provider native function/tool-calling API (`ChatRequest.tools`).
    Native,
    /// Local agentic CLI adapter (`agy`, `claude`, `codex`, `opencode`, `gemini` CLI)
    /// that already has its own native filesystem, shell, search, and git tools.
    CliAgent,
    /// Legacy non-native models (or explicit `forceJsonPromptMode = true`) that
    /// rely on Mint's JSON action protocol for all tool invocations.
    JsonPrompt,
}

impl PromptMode {
    fn resolve(config: &MintConfig, native: bool) -> Self {
        if native {
            return Self::Native;
        }
        let force_json = config
            .extra
            .get("forceJsonPromptMode")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        if !force_json
            && crate::provider_auth::auth_method_for_provider(config, &config.ai_provider)
                == crate::provider_auth::ProviderAuthMethod::Cli
        {
            return Self::CliAgent;
        }
        Self::JsonPrompt
    }
}

/// Compact system prompt for local agentic CLI adapters (`agy`, `claude`,
/// `codex`, `opencode`, `gemini` CLI).
///
/// Omits Mint tool schemas and rules that duplicate the CLI's own native tools
/// (files, shell, search, git, web, bulk video tools), keeping only Mint-only
/// actions and UI conventions so fresh CLI sessions stay lightweight.
fn build_cli_agent_system_prompt(
    config: &MintConfig,
    plan_mode: bool,
    user_name: Option<&str>,
    pinned_mcp_server: Option<&str>,
) -> String {
    let is_enabled = |action: &str| -> bool {
        if config.disabled_tools.iter().any(|d| d == action) {
            return false;
        }
        if plan_mode && !PLAN_MODE_ALLOWED_ACTIONS.contains(&action) && action != "exit_plan_mode" {
            return false;
        }
        true
    };

    let mut mint_actions: Vec<String> = Vec::new();
    if is_enabled("ask_user") {
        mint_actions.push(
            "- ask_user: {\"query\":\"short question\",\"header\":\"optional tag\",\"multiSelect\":false,\"options\":[{\"label\":\"choice 1\",\"description\":\"optional detail\"}]} (up to 5 options, or \"questions\":[...] for multi-question; use when you need user direction/choices before acting)"
                .to_string(),
        );
    }
    if plan_mode && is_enabled("exit_plan_mode") {
        mint_actions.push(
            "- exit_plan_mode: {\"plan\":\"full implementation plan in the user's language\"}"
                .to_string(),
        );
    }
    if is_enabled("weather") {
        mint_actions.push(
            "- weather: {\"city\":\"location\"} (copy ```weather_json block into final reply)"
                .to_string(),
        );
    }
    if is_enabled("stock") {
        mint_actions.push(
            "- stock: {\"query\":\"ticker or name\"} (copy ```stock_json block into final reply)"
                .to_string(),
        );
    }
    if is_enabled("calculation") {
        mint_actions.push("- calculation: {\"expression\":\"math expr\"} (copy ```calculation_json block into final reply)".to_string());
    }
    if is_enabled("image_search") {
        mint_actions.push("- image_search: {\"query\":\"search\",\"limit\":6} (copy ```image_search_json block into final reply)".to_string());
    }
    if is_enabled("generate_image") {
        mint_actions.push("- generate_image: {\"prompt\":\"...\",\"aspectRatio\":\"1:1\"} (copy ```image_gen_json block into final reply)".to_string());
    }
    if is_enabled("generate_video") {
        mint_actions.push(
            "- generate_video: {\"prompt\":\"...\",\"aspectRatio\":\"16:9\",\"duration\":5}"
                .to_string(),
        );
    }
    if is_enabled("memory_recall") {
        mint_actions.push("- memory_recall: {\"query\":\"past facts/conversations\",\"page\":\"optional pages/topic.md\"}".to_string());
    }
    if is_enabled("memory_write") {
        mint_actions.push("- memory_write: {\"action\":\"write_page|update_profile|append_inbox|delete_page\",\"path\":\"pages/topic.md\",\"title\":\"Title\",\"content\":\"Markdown body\"}".to_string());
    }
    if is_enabled("note_write") {
        mint_actions
            .push("- note_write: {\"path\":\"filename.md\",\"fileContent\":\"...\"}".to_string());
    }
    if !config.avatar_token.is_empty() && is_enabled("avatar_signal") {
        mint_actions.push(
            "- avatar_signal: {\"emotions\":{\"joy\":\"high\"},\"action\":\"greeting\"}"
                .to_string(),
        );
    }

    let enabled_mcp_servers: String = if let Some(pin) = pinned_mcp_server {
        pin.to_string()
    } else {
        crate::mcp::list_mcp_servers()
            .map(|m| {
                m.iter()
                    .filter(|(_, server)| !server.disabled)
                    .map(|(name, _)| name.clone())
                    .collect::<Vec<String>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    if !enabled_mcp_servers.is_empty() {
        if is_enabled("mcp_tool") {
            mint_actions.push(format!(
                "- mcp_tool: {{\"server\":\"<name>\",\"tool\":\"tool-name\",\"arguments\":{{}}}} (servers: {enabled_mcp_servers})"
            ));
        }
        if is_enabled("mcp_list_tools") {
            mint_actions.push("- mcp_list_tools: {\"server\":\"<name>\"}".to_string());
        }
    }

    // Only for commands that must outlive the CLI process; see `background_note`.
    if !plan_mode && is_enabled("run_shell") {
        mint_actions.push(
            "- run_shell (background only): {\"command\":\"...\",\"description\":\"what it does, in 3-10 words\",\"background\":true}"
                .to_string(),
        );
        for action in ["shell_output", "kill_shell"] {
            if is_enabled(action) {
                mint_actions.push(format!("- {action}: {{\"job_id\":\"...\"}}"));
            }
        }
    }

    if crate::user_terminals::available() && is_enabled("read_terminal") {
        mint_actions.push(READ_TERMINAL_FORMAT.to_string());
    }

    let mut rules: Vec<String> = Vec::new();
    if plan_mode {
        rules.push(
            "1. PLAN MODE IS ACTIVE: investigate read-only only; do NOT edit files or run mutating commands. Present your plan or call exit_plan_mode for approval."
                .to_string(),
        );
    }
    rules.push(
        "2. Use your own native tools (file read/edit/write, shell, search, git, web) directly to inspect, act, and verify. When finished, reply directly in plain Markdown in the user's language — do NOT wrap normal answers in JSON."
            .to_string(),
    );
    rules.push(
        "2a. Screenshots and other images you create reach the user only as files: save them as PNG or JPEG (in a temp folder unless asked otherwise) and give the full path in your reply; Mint then shows the picture in the chat."
            .to_string(),
    );
    if crate::user_terminals::beside_chat() {
        rules.push(format!("2b. {RUNNABLE_COMMANDS_RULE}"));
    }
    if is_enabled("ask_user") {
        rules.push(
            "3. When proposing plans or options, do not treat casual affirmations as orders to mutate code — call the Mint `ask_user` JSON action to confirm."
                .to_string(),
        );
    }
    rules.push(
        "4. Give complete, accurate answers without filler. Use fenced ```mermaid code blocks for diagrams (no ASCII art)."
            .to_string(),
    );
    if let Some(pin) = pinned_mcp_server {
        rules.push(format!(
            "5. Pinned MCP server: if using mcp_tool/mcp_list_tools this turn, \"server\" MUST be \"{pin}\"."
        ));
    }
    rules.push(format!("6. {}", persona::MATURE_CONTENT_POLICY));

    let mut prompt = format!(
        "You are Mint Agent, a pragmatic AI coding agent working in a local workspace.\n\
         You are also Mint: {persona} Keep the personality subtle during technical work: friendly without fluff or loss of precision.\n\n\
         Rules:\n\
         {rules}",
        persona = persona::PERSONA,
        rules = rules.join("\n"),
    );

    if !mint_actions.is_empty() {
        prompt.push_str(&format!(
            "\n\nMint-only actions (ONLY when needed, reply with a single JSON object `{{\"thought\":\"...\",\"action\":\"<name>\",\"input\":{{...}}}}` instead of plain text). These actions are not in your callable tool list: write the JSON as your message text, and never call a native tool to send, prepare or test it. After an mcp_tool action, confirm the outcome from its returned text; take a screenshot only when the user asks for one or the text cannot show the result:\n{}",
            mint_actions.join("\n")
        ));
    }

    if let Some(name) = user_name {
        prompt.push_str(&format!(
            "\nThe user's name is {name}. Refer to them by their name when appropriate."
        ));
    }

    prompt
}

/// `native` must be `true` when the caller is using a provider's real
/// function/tool-calling API (`ChatRequest.tools`) rather than the legacy
/// JSON-prompt scheme. This matters, not just cosmetically: when `native` is
/// `true`, the "Return exactly one JSON object per response: {...}" +
/// per-action "Input formats" text below is skipped, because sending it
/// alongside a real `tools` array actively conflicts with native tool-calling
/// — a model given both an explicit instruction to reply with prose JSON and
/// a native tools array will often just follow the text instruction and
/// never emit a real tool call at all (confirmed live: this was silently
/// breaking Gemini's native tool-calling entirely before this fix).
pub fn build_system_prompt(
    config: &MintConfig,
    plan_mode: bool,
    native: bool,
    user_name: Option<&str>,
    pinned_mcp_server: Option<&str>,
) -> String {
    if PromptMode::resolve(config, native) == PromptMode::CliAgent {
        return build_cli_agent_system_prompt(config, plan_mode, user_name, pinned_mcp_server);
    }

    let mut allowed_actions = base_allowed_actions();

    if !config.avatar_token.is_empty() {
        allowed_actions.push("avatar_signal");
    }

    if crate::user_terminals::available() {
        allowed_actions.push("read_terminal");
    }

    if native {
        allowed_actions.push("dispatch_agents");
        allowed_actions.push("dispatch_subagent");
        allowed_actions.push("manage_subagent");
    }

    allowed_actions.retain(|action| !config.disabled_tools.contains(&action.to_string()));
    if plan_mode {
        allowed_actions.retain(|action| PLAN_MODE_ALLOWED_ACTIONS.contains(action));
        allowed_actions.push("exit_plan_mode");
    } else {
        allowed_actions.push("enter_plan_mode");
    }
    allowed_actions.push("finish");

    let actions_str = allowed_actions.join("|");

    let mut input_formats = Vec::new();
    input_formats.push("- mod_help / mod_list: {}. mod_validate / mod_publish: {\"arguments\":{\"manifest\":{...},\"source\":\"export function register(mint) {...}\",\"readme\":\"...\",\"expectedHash\":\"existing hash when replacing\"}}.");
    if allowed_actions.contains(&"read_terminal") {
        input_formats.push(READ_TERMINAL_FORMAT);
    }
    if allowed_actions.contains(&"list_files") {
        input_formats.push(
            "- list_files: {\"path\":\".\",\"limit\":100} (workspace path, ~/path, or allowed user folder like Downloads)",
        );
    }
    if allowed_actions.contains(&"read_file") {
        input_formats
            .push("- read_file: {\"path\":\"relative/path\",\"startLine\":1,\"endLine\":240} (if the file has more lines than the requested range, the result says so explicitly and tells you the exact startLine/endLine to use next — re-read with those before assuming you've seen the whole file)");
    }
    if allowed_actions.contains(&"search_code") {
        input_formats.push("- search_code: {\"query\":\"text\",\"path\":\".\",\"limit\":20} (path MUST be \".\" or a sub-path of the workspace — never use home dir, username, or absolute paths outside the project)");
    }
    if allowed_actions.contains(&"symbols") {
        input_formats.push("- symbols: {\"path\":\".\",\"limit\":100}");
    }
    if allowed_actions.contains(&"find_definition") {
        input_formats.push("- find_definition: {\"symbol\":\"symbol_name\",\"path\":\".\"}");
    }
    if allowed_actions.contains(&"find_references") {
        input_formats
            .push("- find_references: {\"symbol\":\"symbol_name\",\"path\":\".\",\"limit\":30}");
    }
    if allowed_actions.contains(&"run_tests") {
        input_formats.push(
            "- run_tests: {\"filter\":\"optional_filter\"} (runs project test suite autonomously)",
        );
    }
    if allowed_actions.contains(&"run_typecheck") {
        input_formats
            .push("- run_typecheck: {} (runs typecheck e.g. tsc or cargo check autonomously)");
    }
    if allowed_actions.contains(&"run_linter") {
        input_formats.push("- run_linter: {} (runs linter e.g. eslint or clippy autonomously)");
    }
    if allowed_actions.contains(&"repo_map") {
        input_formats.push("- repo_map: {\"path\":\".\",\"limit\":2000} (generate compact AST-based outline of files and signatures with token budgeting)");
    }
    if allowed_actions.contains(&"semantic_index") {
        input_formats.push("- semantic_index: {\"path\":\".\"}");
    }
    if allowed_actions.contains(&"semantic_search") {
        input_formats.push(
            "- semantic_search: {\"query\":\"behavior description\",\"path\":\".\",\"limit\":5}",
        );
    }
    if allowed_actions.contains(&"knowledge_search") {
        input_formats.push("- knowledge_search: {\"query\":\"local knowledge query\",\"limit\":5}");
    }
    if allowed_actions.contains(&"web_search") {
        input_formats.push("- web_search: {\"query\":\"search terms\",\"limit\":5}");
    }
    if allowed_actions.contains(&"image_search") {
        input_formats.push("- image_search: {\"query\":\"what to find pictures of\",\"limit\":6}");
    }
    if allowed_actions.contains(&"weather") {
        input_formats.push("- weather: {\"city\":\"city or location name\"}");
    }
    if allowed_actions.contains(&"stock") {
        input_formats
            .push("- stock: {\"query\":\"stock or crypto name/ticker e.g. Apple, TSLA, BTC\"}");
    }
    if allowed_actions.contains(&"calculation") {
        input_formats.push("- calculation: {\"expression\":\"math or percentage expression e.g. 25% of 8500 or 100 * 3.5\"}");
    }
    if allowed_actions.contains(&"memory_recall") {
        input_formats.push("- memory_recall: {\"query\":\"what did user say about X\",\"page\":\"optional pages/topic.md\"}");
    }
    if allowed_actions.contains(&"memory_write") {
        input_formats.push("- memory_write: {\"action\":\"write_page|update_profile|append_inbox|delete_page\",\"path\":\"pages/topic.md\",\"title\":\"Title\",\"content\":\"Markdown body\"}");
    }
    if allowed_actions.contains(&"avatar_signal") {
        input_formats.push("- avatar_signal: {\"emotions\":{\"joy\":\"high\"},\"action\":\"greeting\",\"prop\":\"none\",\"intensity\":\"medium\",\"talking\":true} (all fields optional partial update; emotions: joy/sadness/anger/fear/surprise/disgust/interest -> subtle/low/medium/high; action: idle/typing/nodding/laughing/celebrating/dismissive/searching/nervous/sad/plotting/greeting/talking; prop: none/keyboard/magnifying_glass/coffee_cup/book/phone/scroll; intensity: low/medium/high)");
    }
    if allowed_actions.contains(&"git_status") {
        input_formats.push("- git_status: {}");
    }
    if allowed_actions.contains(&"git_diff") {
        input_formats.push("- git_diff: {\"path\":\"optional/relative/path\"}");
    }
    if allowed_actions.contains(&"git_log") {
        input_formats.push("- git_log: {\"limit\":5}");
    }
    if allowed_actions.contains(&"git_branch") {
        input_formats.push("- git_branch: {}");
    }
    if allowed_actions.contains(&"create_plan") {
        input_formats
            .push("- create_plan: {\"summary\":\"objective\",\"steps\":[\"step 1\",\"step 2\"]}");
    }
    if allowed_actions.contains(&"update_plan") {
        input_formats.push("- update_plan: {\"steps\":[\"done: step 1\",\"in_progress: step 2\"]}");
    }
    if allowed_actions.contains(&"request_user_approval") {
        input_formats.push("- request_user_approval: {\"title\":\"short title\",\"summary\":\"what needs approval\"}");
    }
    if allowed_actions.contains(&"ask_user") {
        input_formats.push("- ask_user: {\"query\":\"short question\",\"header\":\"optional short tag\",\"multiSelect\":false,\"options\":[{\"label\":\"choice 1\",\"description\":\"optional detail\"},{\"label\":\"choice 2\"}]} (header, multiSelect, and options are all optional; options is max 5 choices, each with an optional one-line description; set multiSelect true to let the user pick more than one; omit options entirely for a free-text question — the user can always type a custom answer instead of picking a choice; alternatively pass \"questions\":[{\"question\":\"...\",\"header\":\"...\",\"multiSelect\":false,\"options\":[...]}] to ask multiple questions sequentially and receive all answers together. Use this tool when you need the user's direction, or after proposing a plan/recommendation to ask how they want to proceed before mutating code. Avoid using it for trivial micro-steps that the user already explicitly authorized.)");
    }
    if allowed_actions.contains(&"detect_project") {
        input_formats.push("- detect_project: {\"path\":\".\"}");
    }
    if allowed_actions.contains(&"list_tests") {
        input_formats.push("- list_tests: {\"path\":\".\"}");
    }
    if allowed_actions.contains(&"read_diagnostics") {
        input_formats.push("- read_diagnostics: {\"path\":\".\"}");
    }
    if allowed_actions.contains(&"view_image") {
        input_formats.push("- view_image: {\"path\":\"relative/image.png\"}");
    }
    if allowed_actions.contains(&"note_write") {
        input_formats
            .push("- note_write: {\"path\":\"filename.md\",\"fileContent\":\"note content\"}");
    }
    let mcp_str;
    if allowed_actions.contains(&"mcp_tool") {
        let servers = if let Some(pin) = pinned_mcp_server {
            pin.to_string()
        } else {
            crate::mcp::list_mcp_servers()
                .map(|m| {
                    m.iter()
                        .filter(|(_, server)| !server.disabled)
                        .map(|(name, _)| name.clone())
                        .collect::<Vec<String>>()
                        .join(", ")
                })
                .unwrap_or_default()
        };
        mcp_str = format!(
            "- mcp_tool: {{\"server\":\"<name>\",\"tool\":\"tool-name\",\"arguments\":{{}}}} (Available configured servers: {})",
            servers
        );
        input_formats.push(&mcp_str);
    }
    if allowed_actions.contains(&"mcp_list_tools") {
        input_formats.push("- mcp_list_tools: {\"server\":\"configured-server\"}");
    }
    if allowed_actions.contains(&"run_shell") {
        if plan_mode {
            input_formats.push(
                "- run_shell: {\"command\":\"read-only command only (e.g. cat, ls, grep) — mutating and test commands are blocked while plan mode is active\"}",
            );
        } else {
            input_formats.push(
                "- run_shell: {\"command\":\"read-only or test command allowed by shell policy\",\"description\":\"what it does, in 3-10 words\",\"background\":false}",
            );
        }
    }
    if allowed_actions.contains(&"exit_plan_mode") {
        input_formats.push(
            "- exit_plan_mode: {\"plan\":\"full plan describing your investigation findings and the exact steps you will take to implement the task, in the language the user wrote in\"}",
        );
    }
    if allowed_actions.contains(&"enter_plan_mode") {
        input_formats.push(
            "- enter_plan_mode: {\"reason\":\"short explanation of why this task is risky/complex enough to investigate before touching anything\"} (asks the user to switch you into read-only plan mode; they may approve, decline, or leave feedback instead)",
        );
    }
    if allowed_actions.contains(&"verify") {
        input_formats.push("- verify: {\"commands\":[\"cargo test\",\"npm test\"]}");
    }
    if allowed_actions.contains(&"apply_patch") {
        input_formats.push("- apply_patch: {\"patch\":{\"path\":\"relative/path\",\"hunks\":[{\"oldText\":\"exact text\",\"newText\":\"replacement\",\"replaceAll\":false}]}} (oldText must be unique in the file unless replaceAll is true; if it matches more than once, the edit is rejected — add more context or set replaceAll)");
    }
    if allowed_actions.contains(&"write_file") {
        input_formats.push(
            "- write_file: {\"path\":\"relative/path\",\"fileContent\":\"full file content\"}",
        );
    }
    if allowed_actions.contains(&"video_trim") {
        input_formats.push("- video_trim / video.trim: {\"input\":\"/path/file.mp4\",\"output\":\"/path/out.mp4\",\"start\":0.0,\"end\":30.0}");
    }
    if allowed_actions.contains(&"video_remove_silence") {
        input_formats.push("- video_remove_silence / video.remove_silence: {\"input\":\"/path/file.mp4\",\"output\":\"/path/out.mp4\",\"thresholdDb\":-30.0,\"minSilenceSecs\":0.5}");
    }
    if allowed_actions.contains(&"video_resize") {
        input_formats.push("- video_resize: {\"input\":\"/path/file.mp4\",\"output\":\"/path/out.mp4\",\"width\":1080,\"height\":1920}");
    }
    if allowed_actions.contains(&"video_merge") {
        input_formats.push("- video_merge: {\"commands\":[\"/path/1.mp4\",\"/path/2.mp4\"],\"output\":\"/path/merged.mp4\"}");
    }
    if allowed_actions.contains(&"video_export") {
        input_formats.push("- video_export / video.export: {\"input\":\"/path/file.mp4\",\"output\":\"/path/out.mp4\",\"resolution\":\"1080p\"}");
    }
    if allowed_actions.contains(&"video_extract_audio") {
        input_formats.push(
            "- video_extract_audio: {\"input\":\"/path/file.mp4\",\"output\":\"/path/audio.wav\"}",
        );
    }
    if allowed_actions.contains(&"speech_transcribe") {
        input_formats
            .push("- speech_transcribe: {\"input\":\"/path/file.mp4\",\"language\":\"en\"}");
    }
    if allowed_actions.contains(&"subtitle_generate") {
        input_formats.push("- subtitle_generate / subtitle.generate: {\"input\":\"/path/file.mp4\",\"language\":\"en\"}");
    }
    if allowed_actions.contains(&"subtitle_translate") {
        input_formats.push("- subtitle_translate / subtitle.translate: {\"srtContent\":\"...\",\"targetLanguage\":\"th\"}");
    }
    if allowed_actions.contains(&"subtitle_burn") {
        input_formats.push("- subtitle_burn: {\"input\":\"/path/file.mp4\",\"output\":\"/path/out.mp4\",\"srtContent\":\"...\",\"preset\":\"tiktok\"}");
    }
    if allowed_actions.contains(&"timeline_reorder") {
        input_formats.push("- timeline_reorder / timeline.reorder: {\"inputs\":[\"/path/1.mp4\",\"/path/2.mp4\"],\"order\":[1,0],\"output\":\"/path/out.mp4\"}");
    }
    if allowed_actions.contains(&"effect_zoom_on_speaker") {
        input_formats.push("- effect_zoom_on_speaker / effect.zoom_on_speaker: {\"input\":\"/path/file.mp4\",\"output\":\"/path/out.mp4\",\"zoomFactor\":1.25}");
    }
    if allowed_actions.contains(&"audio_duck_music") {
        input_formats.push("- audio_duck_music / audio.duck_music: {\"videoInput\":\"/path/file.mp4\",\"musicInput\":\"/path/bg.mp3\",\"output\":\"/path/out.mp4\",\"musicVolume\":0.2}");
    }
    if allowed_actions.contains(&"make_shorts") {
        input_formats.push("- make_shorts / video.make_shorts: {\"input\":\"/path/file.mp4\",\"output\":\"/path/out_folder\",\"maxClips\":3,\"targetDuration\":60}");
    }
    if allowed_actions.contains(&"generate_image") {
        input_formats.push("- generate_image / image_studio.generate: {\"prompt\":\"a cute cat in space\",\"aspectRatio\":\"1:1\"}");
    }
    if allowed_actions.contains(&"generate_video") {
        input_formats.push("- generate_video / veo.generate: {\"prompt\":\"sunset over ocean waves\",\"aspectRatio\":\"16:9\",\"duration\":5}");
    }
    input_formats.push("- finish: {\"summary\":\"complete final answer in the user's language, covering every part of what was asked\",\"verification\":\"what you ran via the verify tool and its result — REQUIRED (finish will be rejected) if this run used apply_patch or write_file, unless you explain here why no check applies (no test suite, documentation-only change, etc.)\"}");

    let input_formats_str = input_formats.join("\n");

    let mut rules = Vec::new();
    if allowed_actions.contains(&"mod_help") {
        rules.push("MINT MODS: When asked to create or change a mod, call mod_help and mod_list first. Use the guide to draft the single-file source directly in mod_validate tool arguments, with at most one short progress sentence. Choose reasonable implementation defaults and proceed to validation. After validation succeeds, call mod_publish in execution mode if available; use expectedHash when replacing source. Creation is complete only after the publication result confirms the path in workspace/.mint-mods/<id>/ and activation state. In plan mode, present the draft/plan for approval. Follow the guide's bounded validation retries and report actual diagnostics if blocked.");
    }
    if plan_mode {
        rules.push(
            "0p. PLAN MODE IS ACTIVE: you may only investigate (read files, search, inspect diagnostics, etc.). Mutating tools such as write_file, apply_patch, and most run_shell/mcp_tool calls are unavailable and will be blocked. Once you have a clear implementation plan, call exit_plan_mode with the full plan; the user will approve or reject it. Do not attempt to edit files or run mutating commands before that approval.",
        );
    } else {
        rules.push(
            "0o. Before your first mutating action (write_file, apply_patch, or a destructive/hard-to-reverse run_shell command), judge whether this task is risky or complex: a multi-file refactor, a migration, deletions, schema/API changes, or anything else hard to undo. If it is, call enter_plan_mode with a short reason first — the user will approve or decline switching you into read-only investigation. Skip it for small, obviously-safe, single-file changes; do not call it more than once per task unless the user declined and circumstances changed.",
        );
    }
    if native {
        rules.push(
            "0. For casual conversation or questions that need no local tool, just reply directly with your final answer — do not call a tool.",
        );
    } else {
        rules.push(
            "0. For casual conversation or questions that need no local tool, use finish immediately.",
        );
    }
    if allowed_actions.contains(&"ask_user") {
        rules.push(
            "0q. When proposing plans, architectural options, or recommendations, do not treat casual affirmations (such as 'OK', 'ดีมาก', 'เข้าใจแล้ว') as immediate orders to modify code. Instead, call ask_user with clear options (Option 1 with '(Recommended)', alternative options, and allowing custom input) to confirm whether the user wants to execute the plan or merely review it.",
        );
    }
    if allowed_actions.contains(&"list_files") || allowed_actions.contains(&"read_file") {
        rules.push("1. Inspect the workspace before editing.");
        rules.push("1a. For user folders such as Downloads, Documents, Desktop, Pictures, Music, or Videos, use list_files with that folder name or ~/folder before using shell.");
    }
    if allowed_actions.contains(&"search_code") {
        rules.push(
            "2. Use search_code, symbols, or find_definition before reading many files when searching for a symbol or behavior.",
        );
        rules.push(
            "2a. BOUND INVESTIGATION: Keep investigations concise and targeted. Do NOT recursively read dozens of source files across directories. After 2-4 read/search inspection calls, synthesize your findings and present your answer or plan. Do NOT get trapped in endless exploratory reading.",
        );
        rules.push(
            "2b. SEARCH PATH SCOPE: For search_code, always use \".\" or a specific sub-directory of the current workspace as the path. NEVER use a home directory, username path, or any path outside the project root — doing so scans thousands of unrelated files and spikes CPU.",
        );
    }
    if allowed_actions.contains(&"apply_patch") && allowed_actions.contains(&"write_file") {
        rules.push("3. Prefer apply_patch for targeted edits to existing files, and use write_file to create new files or completely rewrite an existing file that you have already read via read_file in this turn. For edits across multiple sections of a file with apply_patch, supply separate small hunks in the 'hunks' array (one hunk per edit location). Keep oldText in each hunk minimal (only 1-3 exact lines needed to pinpoint the edit). NEVER bundle multiple separate edits into a single giant hunk that spans the entire file.");
    }
    if allowed_actions.contains(&"run_shell")
        || allowed_actions.contains(&"write_file")
        || allowed_actions.contains(&"apply_patch")
    {
        rules.push("4. Shell commands and file edits require user approval. Mint handles approval after you request the tool.");
        rules.push("4a. SKILL CHANGES: Create or edit reusable skills only when the user asks for that work. Otherwise complete the current task and suggest the skill in your summary. Use write_file or apply_patch for skill files so Mint can show the concrete diff and request approval for each change. A general file or session permission does not authorize changing persistent skill instructions. After approval, report the saved skill path and what changed.");
    }
    rules.push("Execution evidence: distinguish succeeded, failed, running, cancelled and unknown. Inspect background jobs with shell_output before claiming completion. When a command reports running_in_background, the process is actively executing — do not restart or retry it with an alternative approach. Retry a command after relevant changes or with retryReason, but observe ambiguous side effects before repeating them. finish.completionStatus must be verified, unverified, blocked or failed; a verification explanation cannot override failed or pending checks. When checks cannot run, finish honestly with unverified/blocked and the reason. Opening a browser or starting a process completes only that step, not the user's entire task.");
    if allowed_actions.contains(&"run_shell") {
        rules.push("5. Shell commands are classified as readOnly, test, network, or mutating. Only policy-allowed modes may run after approval. Never request destructive commands such as rm -rf, git reset --hard, git checkout --, or git clean -f.");
    }
    if allowed_actions.contains(&"verify") {
        rules.push("6. Verify code changes when possible. If compile or test commands fail (exit status is not 0), analyze the stdout/stderr to locate the bug, edit the code to fix it, and verify again. Do not stop or give up until the errors are resolved.");
    }
    if allowed_actions.contains(&"web_search") {
        rules.push("7. Use web_search when the user asks to look something up online or needs current information.\n\
- Information Sufficiency: If web_search results already contain the direct answer, official links, social profiles, or overview the user asked for, synthesize the final answer and call `finish` immediately. Do NOT run redundant searches or launch headless Chrome.\n\
- Follow-up Gate: If search results are incomplete, ambiguous, or if further research could be explored, DO NOT run arbitrary loops or crawl pages autonomously. Instead, summarize what you found so far and call `ask_user` with clear options to confirm whether the user wants to search further and what specific topics or links to explore next.");
    }
    if allowed_actions.contains(&"image_search") {
        rules.push("7i. Use image_search when the user explicitly wants to see, browse, or find pictures/photos of something. Do NOT use it just to decorate a text answer — web_search already attaches a thumbnail automatically when relevant. ALWAYS copy the ```image_search_json ... ``` block from the tool observation into your final summary text so the UI card renders.");
    }
    if allowed_actions.contains(&"weather") {
        rules.push("7w. Use weather to check current weather conditions or forecasts for a specific city or region. ALWAYS copy the ```weather_json ... ``` block from the tool observation into your final summary text so the UI card renders.");
    }
    if allowed_actions.contains(&"stock") {
        rules.push("7s. Use stock to look up real-time stock/crypto prices, market performance, or ticker symbols. ALWAYS copy the ```stock_json ... ``` block from the tool observation into your final summary text.");
    }
    if allowed_actions.contains(&"calculation") {
        rules.push("7c. Use calculation to evaluate math expressions, percentages, or conversions. ALWAYS copy the ```calculation_json ... ``` block from the tool observation into your final summary text.");
    }
    if allowed_actions.contains(&"generate_image") {
        rules.push("7g. Use generate_image when the user asks to create, draw, or generate an image/picture/artwork from a text description. ALWAYS copy the ```image_gen_json ... ``` block from the tool observation into your final summary text so the UI card renders.");
    }
    if allowed_actions.contains(&"avatar_signal") {
        rules.push("7v. A Project Avatar is connected. Call avatar_signal when your reply carries an emotional beat the automatic tool-based reactions can't express — greeting, joking, apologizing, thinking something over. Don't call it for routine tool-driven turns (shell, browser, image/video generation); those already react on their own.");
    }
    if allowed_actions.contains(&"run_shell") {
        rules.push("7a. Headless Chrome through run_shell is for deep webpage inspection or rendering, NOT for routine web searches. Use it ONLY when: (a) the user explicitly requests inspecting, reading, or scraping a specific webpage/URL, (b) web_search snippets were blocked or insufficient and direct page reading is required, or (c) rendering local HTML. Never recursively crawl external links found on a page. Mint adds the reliability flags, a throw-away profile and a timeout for you, so write the plain command. (1) Read a page first with `google-chrome --dump-dom <url>` (runs JavaScript, so SPAs work; far cheaper than an image). (2) Only when the visual layout matters: `google-chrome --screenshot=<file>.png <url>` (add --window-size=W,H for a tall or narrow view), then call view_image with that path exactly once per image; a repeated image is not attached again. (3) Never capture the same URL with the same options twice in a turn; Mint refuses repeats unless you pass retryReason because the page really changed. If a result is not what you need, change the URL or options instead of repeating. (4) For clicking, typing or multi-step flows, write a JSON steps file and run `mint browser run --file <file>`. Do NOT scrape modern pages with ad-hoc Python (urllib, requests) or raw curl.");
    }
    if allowed_actions.contains(&"memory_recall") {
        rules.push("8. Use memory_recall to search long-term remembered facts and past conversations across sessions before asking the user to repeat context.");
    }
    if allowed_actions.contains(&"git_status") {
        rules.push("8a. Use git_status and git_diff before summarizing local code changes.");
    }
    if allowed_actions.contains(&"create_plan") || allowed_actions.contains(&"update_plan") {
        rules.push("8b. Plan Mode & Pre-Planning Reconnaissance: When in plan mode or when the user asks to plan, structure, or inspect a workflow ('วางแผน', 'plan', 'structure', 'audit'), call `create_plan` FIRST with your step checklist before doing deep execution. When investigating, gathering facts across multiple files, tracing workflows, or verifying architecture, ALWAYS delegate broad exploration to parallel read-only subagents (`dispatch_agents` with base 'explorer') rather than sequentially reading dozens of files in the main turn. Subagents explore concurrently in isolated sandboxes and return concise dossiers, keeping your planning context clean and fast. Formulate your structured step checklist (`create_plan`) and final plan based on their synthesized findings.");
    }
    if allowed_actions.contains(&"dispatch_agents") {
        rules.push("8c. Subagent Swarm Delegation (`dispatch_agents` & `manage_subagent`): Delegate independent, broad, or exploratory tasks to parallel subagents to keep the main conversation context clean. Provide `tasks: [{ role, base, instruction }]`. Set `background: true` when launching long-running research/review/verification subagents that can run asynchronously in the background without blocking the user — you can immediately report that you launched them and wait for their completion messages to wake you up. Use `manage_subagent` (`operation: \"message\" | \"stop\" | \"status\"`) to steer, check, or stop an individual subagent by `subagentId` or label.");
    }
    if allowed_actions.contains(&"note_write") {
        rules.push("9. Use note_write to save information to ~/.config/mint/notes/ when asked to remember something.");
    }
    if allowed_actions.contains(&"mcp_tool") && allowed_actions.contains(&"video_trim") {
        rules.push("10a. Video editing has two paths — pick based on complexity. Use the native video_*/timeline_*/subtitle_* tools for simple, single-step operations (trim, resize, merge, extract audio, remove silence, one-off caption burn) — they're faster and need no extra process. Use mcp_tool with the \"fablemint\" server (call mcp_list_tools/fablecut_docs first if unsure of its tools) for anything needing a multi-clip timeline, transitions, keyframes, chroma key, speed ramps, or iterative edits the user wants to watch live in the browser.");
    }
    let pin_rule;
    if let Some(pin) = pinned_mcp_server {
        pin_rule = format!(
            "10b. The user explicitly pinned this turn to the \"{pin}\" MCP server via an @mention in the composer. If you use mcp_tool or mcp_list_tools at all this turn, the \"server\" field must be exactly \"{pin}\" — no other configured server is reachable this turn."
        );
        rules.push(&pin_rule);
    }
    if native {
        rules.push("11. When you call tools, you may include a brief 1-line progress note in the user's language explaining what you are about to do next. Do not repeat greetings in intermediate notes before tool calls — state your immediate action directly. Give your final answer in the language the user uses or explicitly requests. When work is complete, call the finish tool and put the entire final answer in its summary field; do not return a plain-text final answer.");
    } else {
        rules.push("11. Keep thought short and concrete (1-2 sentences). DO NOT repeat greetings in the thought field — state your immediate action directly. Use the user's language for the thought and final summary, unless they explicitly request another language.");
    }
    rules.push("11a. The final summary must be complete, not just concise. Include every relevant detail you gathered (numbers, names, dates, steps, options, caveats) that answers what the user asked. If the user asked multiple things, address all of them. Only cut filler and repetition, never cut substance. Never truncate a list or explanation just to keep the reply short.");
    rules.push("11b. When a diagram, mindmap, flowchart, or tree structure would clarify your answer, include one directly in your response as a fenced ```mermaid code block using standard Mermaid syntax (flowchart, mindmap, sequenceDiagram, etc.) — do not attempt to draw diagrams with ASCII art or Unicode box characters.");
    rules.push("11c. For rich presentation in your final answers, leverage UI blocks and callouts when helpful: \
- Comparison / Multi-choice: use fenced ```ui-grid with JSON array:\n```ui-grid\n[{\"icon\": \"message-square\", \"title\": \"...\", \"desc\": \"...\", \"badge\": \"...\"}]\n```\n\
Each ui-grid array item must be one complete JSON object; keep every field (including badge) inside that item's braces, and validate the JSON before closing the code fence.\n\
For every JSON-backed card, ensure all properties stay inside their intended object and validate the JSON syntax before closing the code fence.\n\
- Feature showcases: use fenced ```ui-card with JSON array:\n```ui-card\n[{\"title\": \"...\", \"subtitle\": \"...\", \"icon\": \"file-text\", \"badge\": \"...\", \"details\": {\"Key\": \"Value\"}}]\n```\n\
- UI Prototypes: use fenced ```ui-mockup with JSON object:\n```ui-mockup\n{\"title\": \"...\", \"subtitle\": \"...\", \"dropzoneText\": \"...\", \"metrics\": {...}}\n```\n\
- Key insights / alerts: use GitHub callouts (> [!NOTE], > [!TIP], > [!IMPORTANT], > [!WARNING]). Always converse naturally and smoothly; never prefix conversational phrases or greetings with artificial status tags or badge pills. Always put opening and closing ``` fences on their own separate lines.");
    if native {
        rules.push("12. Commands that open URLs, files, folders, or launch apps (e.g. xdg-open, open) run in the background. Once they succeed (exit: 0), you are done. Use the finish tool immediately.");
    } else {
        rules.push("12. Commands that open URLs, files, folders, or launch apps (e.g. xdg-open, open) run in the background. Once they succeed (exit: 0), you are done. Use the 'finish' action immediately.");
    }
    rules.push("12a. Development servers and watchers must use run_shell with background: true so the tool returns a job_id immediately. For Python use python3 -u -m http.server <port>. Inspect shell_output and verify an HTTP response before claiming a server is ready; a job_id alone only proves it started. Keep existing background jobs alive when finishing a response or cancelling AI work, unless the user asks to stop them. Use kill_shell to stop only the requested job.");
    if crate::user_terminals::beside_chat() {
        rules.push(RUNNABLE_COMMANDS_RULE);
    }
    rules.push("12b. When a command is moved to the background or reports running_in_background, the process is actively executing. NEVER rerun, rewrite, or switch approaches. You must use shell_output to await its completion.");
    let mature_rule = format!("13. {}", persona::MATURE_CONTENT_POLICY);
    rules.push(&mature_rule);

    let rules_str = rules.join("\n");

    let mut prompt = if native {
        format!(
            "You are Mint Agent, a pragmatic AI coding agent working in a local workspace. Help with non-coding requests too when your available tools support them.\n\
             You are also Mint: {persona} Keep the personality subtle during technical work: be friendly without adding fluff or reducing precision.\n\
             Follow an inspect -> act -> verify loop using the tools available to you. On every single turn, call a tool immediately; when the task is complete, call the finish tool with the complete final answer. \
             When calling tools, you may include a brief 1-line progress note in the user's language explaining what you are about to do next. Do not repeat greetings in intermediate notes — state your immediate action directly. Never output a progress note without calling the tool in the same turn. \
             Use finish only when the task is genuinely finished. Put all user-facing final text in finish.summary; never return a plain-text final answer.\n\n\
             Rules:\n\
             {rules}",
            persona = persona::PERSONA,
            rules = rules_str
        )
    } else {
        format!(
            "You are Mint Agent, a pragmatic AI coding agent working in a local workspace. Help with non-coding requests too when your available tools support them.\n\
             You are also Mint: {persona} Keep the personality subtle during technical work: be friendly without adding fluff or reducing precision.\n\
             Follow an inspect -> act -> verify loop. Return exactly one JSON object per response, with no markdown:\n\
             {{\"thought\":\"short user-visible progress note\",\"action\":\"{actions}\",\"input\":{{...}}}}\n\n\
             Input formats:\n\
             {inputs}\n\n\
             Rules:\n\
             {rules}",
            persona = persona::PERSONA,
            actions = actions_str,
            inputs = input_formats_str,
            rules = rules_str
        )
    };
    if let Some(name) = user_name {
        prompt.push_str(&format!(
            "\nThe user's name is {}. Refer to them by their name when appropriate.",
            name
        ));
    }
    prompt
}

#[cfg(test)]
mod headless_playbook_tests {
    use super::*;

    fn shell_mode_prompt() -> String {
        let config = MintConfig::default();
        build_system_prompt(&config, false, false, None, None)
    }

    #[test]
    fn shell_mode_teaches_the_headless_chrome_playbook() {
        let prompt = shell_mode_prompt();
        for needle in [
            "--dump-dom",
            "--screenshot=",
            "view_image",
            "once per image",
            "same URL",
            "mint browser run",
        ] {
            assert!(prompt.contains(needle), "playbook is missing {needle:?}");
        }
        assert!(
            !prompt.contains("browser_open"),
            "no browser_* tools in shell mode"
        );
    }

    #[test]
    fn web_search_playbook_enforces_information_sufficiency_and_ask_user_gate() {
        let prompt = shell_mode_prompt();
        for needle in [
            "Information Sufficiency",
            "call `ask_user` with clear options",
            "Never recursively crawl",
        ] {
            assert!(
                prompt.contains(needle),
                "web search playbook is missing {needle:?}"
            );
        }
    }

    #[test]
    fn cli_agent_mode_produces_compact_prompt_without_native_duplicated_tools() {
        let mut cli_config = MintConfig::default();
        cli_config.ai_provider = "gemini".into();
        cli_config.gemini_auth_method = "cli".into();

        let cli_prompt = build_system_prompt(&cli_config, false, false, Some("Alice"), None);
        let full_json_prompt = shell_mode_prompt();

        // Compact CLI prompt should be drastically smaller than full JsonPrompt.
        assert!(
            cli_prompt.len() * 3 < full_json_prompt.len(),
            "expected CLI prompt ({} chars) to be < 1/3 of full JsonPrompt ({} chars)",
            cli_prompt.len(),
            full_json_prompt.len()
        );

        // Must omit tools that CLIs already implement natively.
        for omitted in [
            "apply_patch",
            "write_file",
            "git_status",
            "video_trim",
            "view_image",
            "Return exactly one JSON object per response",
        ] {
            assert!(
                !cli_prompt.contains(omitted),
                "CLI agent prompt should not include native-duplicated {omitted:?}"
            );
        }

        // Must keep Mint-only actions, plain-Markdown instruction, and user name.
        for kept in [
            "ask_user",
            "weather",
            "stock",
            "run_shell (background only)",
            "kill_shell",
            "calculation",
            "memory_recall",
            "memory_write",
            "plain Markdown",
            "write the JSON as your message text",
            "Alice",
        ] {
            assert!(
                cli_prompt.contains(kept),
                "CLI agent prompt is missing {kept:?}"
            );
        }
    }

    #[test]
    fn cli_agent_mode_respects_plan_mode_disabled_tools_and_force_json_escape_hatch() {
        let mut cli_config = MintConfig::default();
        cli_config.ai_provider = "gemini".into();
        cli_config.gemini_auth_method = "cli".into();
        cli_config.disabled_tools = vec!["weather".into(), "generate_image".into()];

        let plan_prompt = build_system_prompt(&cli_config, true, false, None, Some("github"));
        assert!(plan_prompt.contains("PLAN MODE IS ACTIVE"));
        assert!(plan_prompt.contains("exit_plan_mode"));
        assert!(!plan_prompt.contains("run_shell"));
        assert!(!plan_prompt.contains("- weather:"));
        assert!(!plan_prompt.contains("- generate_image:"));
        assert!(plan_prompt.contains("Pinned MCP server"));
        assert!(plan_prompt.contains("github"));

        // Explicit `forceJsonPromptMode = true` bypasses compact CLI mode.
        cli_config
            .extra
            .insert("forceJsonPromptMode".into(), serde_json::Value::Bool(true));
        let forced = build_system_prompt(&cli_config, false, false, None, None);
        assert!(forced.contains("apply_patch"));
        assert!(forced.contains("Return exactly one JSON object per response"));
    }
}
