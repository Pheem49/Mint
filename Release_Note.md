# Release Notes - Mint Agent v1.18.3

ToS-compliant provider authentication, official CLI bridge live discovery & quota (`codex app-server`, `claude`, `agy`), interactive `$skill` bottom-drawer previews, `agy / CLI` live Subagent/Swarm & `/plan` parity, and clickable sticky prompt jump-up navigation — synced across Full-Screen TUI / CLI, Desktop UI, and Web UI.

---

## Full-Screen TUI, CLI Bridge & Cross-Platform UX Upgrades (CLI, Desktop & Web)
- **Async Background Subagents, Live Subagent Thinking, Per-Subagent Stop & Interactive Steering (`swarm/manager.rs`, `swarm/{mod,batch,permissions}.rs`, `orchestration/{types,agent_loop,decision_parsing,mod,stream_retry}.rs`, `prompts/{agent,tool_catalog}.rs`, `tools/plugins_mcp.rs`, `api_server/routes/subagents_live.rs`, `src-tauri/src/commands/subagents.rs`, `shared/subagents/{types,transport,controller}.ts`, `shared/components/activity/SubagentInspectorPanel.tsx`, `ChatPanel.tsx`, `src/css/chat.css`, `src-web/css/chat.css`, `chat_tui/{mod,state}.rs`, `slash_commands/handlers.rs`)**:
  - Upgraded the Swarm/Subagent runtime with a process-wide `SubagentManager` supporting non-blocking **background subagents** (`dispatch_agents(..., background: true)`), live **`N subagent(s) running`** status indicators across Desktop, Web, and Full-Screen TUI, and automatic reactive **parent wake-up** to synthesize findings when background subagents finish.
  - Added per-subagent live **Thinking (`Thinking for Ns` / `Thought for Ns`)** streaming scoped to each subagent without polluting the parent's thought drawer, individual **Stop** cancellation (`stop(subagent_id)`) that leaves sibling subagents and the parent untouched, and interactive **`Message subagent...`** steering/follow-up conversations (queueing while running or resuming completed subagents) in `SubagentInspectorPanel`, `manage_subagent`, and TUI `/subagent live | msg | stop`.
- **Co-op Multi-Agent Collaborative Workspace — Full Agentic Team Channels & 1-on-1 DMs (`coop/{mod,types,schema,store,runtime}.rs`, `agent_loop.rs`, `memory/{mod,schema,sessions}.rs`, `slash/mod.rs`, `slash-commands.json`, `api_server/routes/coop.rs`, `src-tauri/src/commands/coop.rs`, `shared/coop/{types,transport,controller}.ts`, `shared/components/coop/{CoopPage,CoopRoomList,CoopTimeline,CoopInspector,CoopModals}.tsx`, `shared/css/coop.css`, `DashboardSidebar.tsx`, `MintDashboard.tsx`, `CommandPalette.tsx`, `SlashSuggestions.tsx`, `src/tauri.ts`, `src-web/tauri.ts`, `slash_commands/coop.rs`, `chat_tui/{state,transcript,render}.rs`, `command_ui.rs`, `interactive.rs`)**:
  - Added **Co-op**, a persistent multi-agent workspace across **Full-Screen TUI (`/co-op`)**, **Desktop UI**, and **Web UI** where users coordinate multiple specialized full-agentic AI teammates in shared group channels or 1-on-1 DMs with per-agent provider/model overrides, custom system prompts, read-only vs full tool permissions, and workspace binding.
  - Supports **Lead-led** delegation (Team Lead coordinates and dispatches parallel `<coop_delegate>` subtasks to teammates), token-efficient **Broadcast** mode (lightweight single-turn router selects only relevant teammates so unrelated agents stay quiet), plus `@handle` targeted mentions and `@all` full-team overrides at any time.
  - Ships with an idempotently seeded 4-agent starter team (`Atlas` Team lead, `Forge` Builder, `Scout` Research, `Pulse` Signals & QA) and `#general` room on first launch, one-click import from existing `.agents/subagents/*.md` and `~/.config/mint/mint-agents/*.md`, parallel read-only execution with automatic per-workspace write-lane serialization to prevent concurrent file edit collisions, live per-agent streaming + tool approvals, and unified cancellation.
- **Reliable Live CLI Model Discovery, In-Flight Deduplication & Cross-Platform Refresh (`slash/models.rs`, `model_fetcher.rs`, `opencode.rs`, `api_server/routes/misc.rs`, `src-tauri/src/commands/settings.rs`, `models_popup.rs`, `shared/hooks/useProviderModels.ts`, `src/hooks/useProviderModels.ts`, `src-web/hooks/useProviderModels.ts`, `src/tauri.ts`, `src-web/tauri.ts`, `ModelSelectorPopover.tsx`, `SettingsWindow.tsx`, `model-selector.css`)**:
  - Unified CLI model caches (`agy`, `codex`, `claude`, `opencode`) behind a singleflight TTL cache (`CliModelCache`) with `invalidate_provider_models_cache()` (clearing CLI, OpenCode Zen, Gemini OAuth, and HTTP API caches cleanly), preventing concurrent startup requests from spawning duplicate overlapping CLI probes and allowing force-refresh to clear stale partial catalogs immediately.
  - Wired Full-Screen TUI `Ctrl+R`, Web API `/api/models?refresh=1`, and Desktop Tauri `fetch_provider_models(..., forceRefresh)` to invalidate cached models on demand, gated Desktop/Web `useProviderModels` in both `ModelSelectorPopover` and `SettingsWindow` until settings finish loading, and added an inline **Refresh available models** button (including Ollama) plus automatic stale-TTL re-fetch on opening `ModelSelectorPopover`.
- **Full OpenCode Support — Dual Auth (Zen API Key + CLI Bridge) (`opencode.rs`, `openai_responses.rs`, `cli_bridge.rs`, `chat/mod.rs`, `openai.rs`, `anthropic.rs`, `gemini.rs`, `provider_auth.rs`, `config.rs`, `slash/models.rs`, `commands_auth.rs`, `models_popup.rs`, `auth_popup.rs`, `wizard.rs`, `GeneralTab.tsx`, `ModelSelectorPopover.tsx`, `ProviderAuthSelector.tsx`, `ProviderBrandIcon.tsx`, `SettingsWindow.tsx`, `ChatPanel.tsx`, `MintDashboard.tsx`, `AgentsTab.tsx`)**:
  - Wired `opencode` end-to-end across Core, Full-Screen TUI / CLI, Desktop UI, and Web UI with dual authentication (**`API Key` (OpenCode Zen)** and **`OpenCode CLI` Bridge**, defaulting to `cli` for backwards compatibility).
  - Added deep multi-protocol **OpenCode Zen API** support (`https://opencode.ai/zen/v1/models` live catalog + `OPENCODE_API_KEY` validation via `Test Connection`), routing each Zen model to its exact native protocol (`chat-completions`, `messages`, `generate-content`, and a new OpenAI `/responses` streaming adapter for GPT-5/Codex models) with full Mint Native Agent Loop, tool calling, MCP, Mods, and Sandbox support.
  - Added full `opencode v2.x` CLI Bridge NDJSON stream parsing (`opencode run --format json --archived [--thinking] [--agent plan | --auto] [--model ...] [--file ...]`, `reasoning`, `tool_use` diff normalization, `text`, `step_finish` token accounting, and `~/.opencode/bin` fallback resolution), live model discovery for both `api_key` and `cli` modes with `Free` badges, and `Ctrl+A` / Settings / Onboarding auth mode switching across all three interfaces.
- **Full-Screen TUI Visual Polish & Clickable Inline-Collapsible Turn Activity (`chat_tui/state.rs`, `chat_tui/render.rs`, `chat_tui/mod.rs`, `agent_loop.rs`)**:
  - Moved the `MintCLI` ASCII banner and provider info box into the scrollable transcript so it scrolls naturally out of view as conversations grow, and moved shortcut hints (`? /help · F7 mods · F6 classic · Ctrl+T thought · Ctrl+D exit`) to a quiet muted footer row.
  - Added clickable inline-collapsible turn activity headers (`▸ Worked for ... · Thought ... · ✓ Verified`, highlighting in blue on mouse hover and expanding `▾` inline with `│ `-railed Markdown-bold thought excerpts, tool cards, mid-turn provider fallback notices, and verification summaries) alongside a compact inline mint-green `● ` assistant reply prefix and calmer `› ` user message bubbles / sticky headers.
  - Upgraded `↓ Back to bottom · End` to an opaque pill surface (`USER_MESSAGE_BACKGROUND`) with cell clearing so transcript text never bleeds through, replaced the high-contrast scrollbar with a subtle muted track/thumb without arrow caps, and normalized the `⚠ Switched provider:` icon to avoid variation-selector overlap in Linux terminals.
- **Prevented Background `stderr` Diagnostics from Corrupting Full-Screen TUI (`lib.rs`, `linked_folders.rs`, `memory_skill.rs`, `semantic.rs`, `chat_tui/mod.rs`)**:
  - Added a process-wide RAII diagnostic suppression guard (`suppress_stderr_diagnostics()` / `log_background_warning()`) in `mint-core` and held it for the active lifetime of `ChatTui` (`enter` / `suspend` / `resume` / `Drop`), stopping background task errors (such as transient `503 Service Unavailable` failures in linked-folder note writes or auto-memory updates) from writing raw text over the alternate screen and desyncing the TUI layout while preserving `stderr` logs for Desktop, Web/API server, and Classic CLI.
  - Drained `mint_core::take_linked_folder_notices()` inside `ChatTui::read_input` so successful linked-folder note saves surface cleanly as TUI notices matching Classic CLI.
- **Interactive Bottom-Drawer `$skill` Preview & Clean Frontmatter (`skill_popup.rs`, `command_ui.rs`, `interactive.rs`, `skills.rs`, `SkillsView.tsx`)**:
  - Replaced raw `Command ›` `SKILL.md` transcript dumps on `$skill` invocation with a dismissible bottom-drawer modal matching `/models` and `/memory`: defaults to a compact **Summary** view (skill badge, shortened path, frontmatter-free description, task preview, and `Activate / Inspect / Cancel` actions) with a `Tab`-switchable, scrollable Markdown **Instructions** tab.
  - Leaves a clean single-line `✦ Skill activated: <name> [Scope] · <path>` notice in the transcript after activation and fixes `Esc` in `FullScreenCommandUi::prompt_confirm` so cancelling always returns `false`.
  - Added shared `strip_skill_frontmatter()` and YAML quote unescaping in `mint-core` and mirrored frontmatter stripping in Desktop/Web `SkillsView.tsx` detail modals.
- **Live Subagent & Swarm Tracking for `agy / CLI` Bridge (`cli_subagents.rs`, `cli_bridge.rs`, `chat/mod.rs`, `stream_retry.rs`, `orchestration/mod.rs`)**:
  - Added `ExternalSubagentWatcher` and `step_type: "subagent"` / `system_message` parsing for `agy --output-format stream-json`, incrementally tailing active subagent `transcript.jsonl` files (`log_uri`) to emit live subagent tool calls (`ExternalToolStart`/`ExternalToolEnd` with `subagent` scope, including `startLine`/`endLine` normalization) and `ExternalSubagentStarted` / `ExternalSubagentFinished` lifecycle events.
  - Brings full Swarm Panel cards, live subagent activity, and Desktop/Web Subagent DAG & Status Strip parity to `agy / CLI` turns in both Agent Mode and Direct Chat Mode.
- **Clickable Sticky Prompt Header & Jump-Up Navigation (`state.rs`, `render.rs`, `chat_tui/mod.rs`, `VirtualChatHistory.tsx`, `ChatPanel.tsx`, `src/css/chat.css`, `src-web/css/chat.css`)**:
  - Added a pinned sticky prompt header at the top of the transcript whenever the active or historical turn's user prompt scrolls out of view; clicking jumps straight back up to that prompt without overlapping the target bubble.
  - In Full-Screen TUI, single-clicking a visible `You ›` prompt bar walks cleanly upward to the previous conversation turn without interfering with drag-to-copy text selection.
- **Full `/plan` Mode Parity for CLI Bridges & Upgraded 3-Way Plan Review (`agent_loop.rs`, `cli_bridge.rs`, `agent.rs`, `interactive.rs`, `ApprovalCard.tsx`, `MintDashboard.tsx`)**:
  - Propagated `plan_mode` into `ChatRequest` and external CLI bridge invocations (`--mode plan` for `agy`, `--permission-mode plan` for `claude`, `--sandbox read-only` for `codex`) and suppressed premature raw text streaming while `plan_mode` is active.
  - Automatically promotes complete plain-text plan replies produced in `plan_mode` into `exit_plan_mode` (while leaving provider-truncated `length` / `max_tokens` responses unpromoted so their truncation warning is preserved instead of presenting an incomplete plan for approval), so CLI Bridge turns render the **Proposed Plan** card and **Review Plan** approval flow across CLI, Desktop, and Web, carrying the approved or revised plan text into the next CLI turn and ending cleanly when the user keeps the plan without implementing yet.
  - Upgraded **Review Plan** to 3 actions across CLI, Desktop, and Web (**Approve & implement**, **Revise with feedback...**, **Keep plan (stay in plan mode)**) with live Plan/Agent mode synchronization.
- **Borderless Surface & Reduced Capsule Fatigue (Desktop & Web UI)**:
  - Removed nested capsule borders and opaque bands from `.chat-header`, breadcrumb/session/action/Tools controls, composer selectors (workspace, model, mode, tool/capture buttons), and sidebar action controls (`+ New chat`, account footer) across Desktop (`src/renderer/src/css/`) and Web (`src/renderer/src-web/css/`) so visual focus stays on the conversation.
- **Redesigned Interactive `MermaidCard` & Fullscreen Diagram Viewer (`MermaidCard.tsx`, `mermaidTheme.ts`, `mermaid-card.css`, `markdown.tsx`)**:
  - Rebuilt Mermaid rendering across Chat and Tools Panel Markdown previews with a refined, high-contrast theme (`dark`, `light`, `midnight`, `studio`, and `monochrome`) featuring elevated node surfaces, Thai-friendly typography (`Inter`, `Noto Sans Thai`), automatic diagram-kind badges, and `khroma`-safe hex color resolution.
  - Added an interactive dot-grid canvas with auto-fit sizing, drag-to-pan, `Ctrl/Cmd + Scroll` zoom, floating zoom HUD (`-`, `% / Fit`, `+`, `1:1`), inline **Diagram / Code** switcher, fullscreen Lightbox modal (double-click or Expand button, with scroll-zoom and `+`/`-`/`0`/`Esc` shortcuts), SVG download, and explicit error banners with a **Retry** action.
  - Made `renderCodeCard` fence language matching case-insensitive (`mermaid`, `Mermaid`, `MERMAID`).
- **Cleaner Code Block Line-Number Defaults & `Lines` Toggle (`ChatCodeBlock.tsx`, `ArtifactPreviewPanel.tsx`, `src/index.css`, `src-web/index.css`)**:
  - Hid line numbers by default in Chat snippets and `MermaidCard` code views for cleaner reading while keeping line numbers enabled by default when viewing full workspace files in `ArtifactPreviewPanel`.
  - Replaced the ambiguous `#` toggle with a `ListOrdered` icon + `Lines` label, accessible `aria-pressed` state, and tinted active pill styling across Desktop and Web.
- **Desktop & Web Bundle and Runtime Performance Optimization (`vite.config.ts`, `vite.config.web.ts`, `ToolSurfacePage.tsx`, `MintDashboard.tsx`, `ChatPanel.tsx`, `ApprovalCard.tsx`, `error-recovery.tsx`, `src/css/dashboard.css`, `src-web/css/dashboard.css`)**:
  - Lazy-loaded `TerminalDock` (`@xterm/xterm`), `VoicePoweredOrb` (`ogl`), `GeminiLiveOverlay`, `SubagentInspectorPanel`, `DiffReviewModal`, `ScreenCaptureDialog`, and Desktop-only `DesktopTitlebar`, removing redundant eager `code-review.css` imports and splitting long-cached `vendor-react` and `vendor-markdown` chunks (~34% smaller Web / ~33% smaller Desktop JS payload across boot + chat + Tools Panel; `ToolSurfacePage` cut by 93.8%).
  - Memoized `VirtualChatHistory`'s `renderRow` callback in `ChatPanel` to stop re-rendering the virtualized chat list on every composer keystroke, and coalesced `handleChatScroll` layout reads/state updates via `requestAnimationFrame`.
- **Fixed Virtualized Chat Row Overlap After Smooth Scroll & Panel Resize (`VirtualChatHistory.tsx`)**:
  - Supplied direct DOM measurement (`measureVirtualRow`) so remounted rows never reuse stale cached heights, invalidated cached sizes when the chat container width changes (e.g. toggling the Tools Panel), and reconciled mounted row heights once scrolling settles so no turn remains stuck at the `320px` estimate.

## ToS-Compliant Provider Auth & Removal of External Credential Harvesting
- **Removed OpenAI ChatGPT Subscription OAuth & External CLI Token Harvesting (`provider_auth.rs`, `openai.rs`, `provider_usage.rs`, `profile_oauth.rs`, `settings.rs`, `ProviderAuthSelector.tsx`, `auth_popup.rs`, `wizard.rs`)**:
  - Removed hardcoded first-party Codex CLI OAuth client ID, `~/.codex/auth.json` reading/import (`/auth import`, `mint auth import`, Desktop/Web `importProviderCliAuth`), and all direct calls to undocumented consumer web endpoints (`chatgpt.com/backend-api/codex/responses`, `chatgpt.com/backend-api/codex/models`, and `chatgpt.com/backend-api/wham/usage`).
  - Mint now strictly never reads or imports `~/.codex/auth.json`, `~/.gemini/oauth_creds.json`, or `~/.claude/` credentials across any platform.
  - Legacy configs containing `openaiAuthMethod: "oauth"` automatically coerce to `api_key` on load without breaking existing setups; OpenAI now supports **API Key** (`api.openai.com/v1`) and **Codex CLI Bridge** (`codex`).
  - Retained **Google Account OAuth** strictly via bring-your-own Google Cloud OAuth Client ID (`GEMINI_OAUTH_CLIENT_ID`), with optional `GEMINI_OAUTH_SCOPES` override and remote revocation via `oauth2.googleapis.com/revoke`.
  - Added clear personal-local-use ToS notices to CLI Bridge modes across Settings and documentation.

## Dynamic Provider Model Discovery & Live CLI Quota (CLI, Desktop & Web)
- **Official OpenAI Codex CLI Live Models & Quota via `codex app-server` (`codex_app_server.rs`, `models.rs`, `provider_usage.rs`, `config.rs`)**:
  - Added a dedicated `codex app-server` JSON-RPC 2.0 stdio client (`codex -s read-only -a never app-server`) with RAII process cleanup and a 6-second timeout — zero `~/.codex/auth.json` access and zero direct private web calls.
  - Wired `model/list` (`fetch_codex_cli_models_cached()`, 10-minute cache + `OPENAI_CODEX_CLI_MODELS` fallback) so Free, Plus, and Pro accounts see the exact models available to their local `codex` session (e.g. `gpt-6-luna`, `gpt-5.6-luna`).
  - Wired `account/rateLimits/read` in `provider_usage.rs` (60-second cache, fetched in parallel alongside `agy usage --json`) to display live 5-hour / daily / weekly remaining quota and reset countdowns in `/usage`, `mint usage`, Model Selector, and Usage Dashboard.
  - Added `gpt-6` family support (`272K` context window and native reasoning effort).
- **Live Claude Code CLI Model Discovery (`models.rs`, `config.rs`, `models.ts`)**:
  - Added `fetch_claude_cli_models_cached()` using the official `claude -p --input-format stream-json --output-format stream-json --verbose` `initialize` control request (zero tokens consumed, no `~/.claude/` credential access, 6-second timeout, 10-minute cache + fallback) to discover the latest models installed in Claude Code CLI (e.g. `claude-opus-5-5`, `claude-fable-5-1`, `claude-sonnet-5-5`, `claude-haiku-4-5-20251001`).
  - Added native thinking support for `fable-5` models across Rust core and Desktop/Web UI.
- **Unified 6-Second Timeout Guard for All CLI Metadata & Quota Probes (`cli_probe.rs`, `codex_app_server.rs`, `models.rs`, `provider_usage.rs`)**:
  - Added a shared bounded-timeout subprocess runner (`cli_probe::run_child_with_timeout()` and `run_cli_output_with_timeout()` with RAII kill/reap and 6-second hard timeout) used across `codex app-server`, `agy models`, and `agy usage --json` so all CLI probes (`agy`, `codex`, `claude`) share identical hang protection.
- **Live Google Gemini OAuth Model Discovery (`model_fetcher.rs`, `models.rs`)**:
  - Added `fetch_gemini_models_oauth()` to query `generativelanguage.googleapis.com/v1beta/models?pageSize=100` with the active Google OAuth `Bearer` token (including automatic 401 refresh and per-account caching), bringing full live model discovery parity to all three Gemini auth modes (API Key, Google Account OAuth, and `agy` / Gemini CLI).
- **Prevent Browser Password-Manager Autofill in Settings (`SettingsWindow.tsx`, `ApiKeyInput.tsx`, `ProviderAuthSelector.tsx`)**:
  - Added `type="search"` + `autoComplete="off"` on the Settings navigation search box and `autoComplete="new-password"` + password-manager ignore attributes on API Key and OAuth Client Secret inputs so browsers no longer autofill saved email/passwords into Settings fields.

## Removal of Redundant Plugins System & Discord RPC (CLI, Desktop & Web)
- **Consolidated Integrations Around MCP Servers (`crates/mint-core`, `crates/mint-cli`, `src-tauri`, `src/renderer`)**:
  - Removed the legacy built-in Plugins subsystem (`plugins.rs`, `oauth.rs`, `plugins_cli.rs`, `PluginsView.tsx`, `PluginsTab.tsx`, `oauthManager.ts`, `nativePlugins.ts`), the `run_plugin` agent tool, `/api/oauth/*` endpoints, `mint plugins`, `/plugins`, `/plugin enable|disable`, and Desktop Discord Rich Presence (`discord_rpc.rs`).
  - Removed Plugins navigation entries from the sidebar **More** popover, account menu, and **Settings** across Desktop UI and Web UI, and streamlined `mint setup` into a 2-step flow (Tools → Launch).
  - Extracted shared SVG extension icons into `src/renderer/shared/constants/extensionIcons.tsx` for Skills, MCP Servers, Scheduled Tasks, and Linked Folders.
  - Preserved the Gateway Email Bridge by moving Gmail OAuth token refresh and header sanitization directly into `crates/mint-core/src/integrations/channels.rs` (`mint gmail auth` continues to work unchanged).

## Version Bump to `v1.18.3` (Workspace-Wide)
- Updated all workspace and app manifests from `1.18.2` to `1.18.3` across `Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`, `apps/mint-companion/package.json`, `apps/mint-companion/src-tauri/tauri.conf.json`, `BUILD_AND_RELEASE.md`, `PRODUCT.md`, and CLI TUI labels (`wizard.rs`, `setup.rs`).

---

## 🔓 First Run — Unsigned Build Warnings

The desktop installers (`mint-agent_windows_x64.exe`, `mint-agent_macos_arm64.dmg`)
and the standalone `mint-cli_*` binaries are **not yet code-signed**, so the OS
warns you the first time you open them. This is expected. Installing via
`install.sh` / `install.ps1` downloads the matching release binary and verifies
its checksum. Installing via `npm` remains the source-build path.

**macOS** — clear the quarantine flag:

```bash
xattr -dr com.apple.quarantine /Applications/Mint.app     # desktop app
xattr -d com.apple.quarantine ./mint-cli_macos_arm64      # CLI binary
```

Or right-click the app → **Open** → **Open**.

**Windows** — on the SmartScreen prompt: **More info** → **Run anyway**.
