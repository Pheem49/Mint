# Release Notes - Mint Agent v1.18.2

## CLI Bridge Live Tools, Inline Diffs, Interleaved Thoughts & Image Attachments (CLI, Desktop & Web)
- **Live Tool Cards & Telemetry for CLI Bridges (`cli_bridge.rs`, `stream_retry.rs`, `agent_loop.rs`, `tool_activity.rs`, `agentProgress.ts`, `agentActivity.ts`)**:
  - Bridged NDJSON tool lifecycle events from `agy`, `claude`, `codex`, and `gemini` CLI subprocesses into Mint's unified `AgentProgress::ToolStart` / `ToolEnd` and `RunTelemetrySummary` pipeline, displaying live tool activity cards (`Analyzed`, `Edited`, `Created`, `Ran`) and accurate `X tools · Y files changed` counts across CLI TUI, Desktop UI, and Web UI.
  - Added before/after file snapshotting with `similar::TextDiff` in `CliToolTracker` so CLI bridges that omit diff payloads (such as `agy`'s path-only `edit_file`) still render colored inline diffs (`+N -M`, `-old`/`+new`) and unified diff details (`Ctrl+O`).
  - Added per-step interleaved `Thought · Xs` extraction for `agy` (`agent_response` `thinking_tokens` + `duration_seconds`), Claude Code CLI (`thinking` blocks), Codex CLI (`reasoning` items), and Gemini CLI (`thought` events).
  - Passed active workspace `root` via `ChatRequest::workspace_path` so Desktop/Web CLI bridges execute in the right project directory.
- **Image Attachment Materialization for CLI Bridges (`cli_bridge.rs`)**:
  - Materialized attached `ContentBlock::Image` and `image_data_uri` payloads into temporary local files referenced as `@<path>` for CLI backends (e.g. `agy`), with automatic RAII cleanup after each turn.
- **Per-Model Thinking Effort Sync in TUI `/models` Popup (`models_popup.rs`)**:
  - Initialized and synced Thinking effort from `config.resolved_thinking()` (respecting `model_thinking_configs`) and persisted per-model overrides via `set_model_thinking(...)` on `Ctrl+E` + `Enter`, matching `/thinking` and Desktop/Web UI.

## Sidebar Projects Auto-Ordering (Web & Desktop)
- **Move Active Chatted Project to Top (`src/renderer/shared/utils/sidebarProjects.ts`, `DashboardSidebar.tsx`)**:
  - Automatically promotes a project to the top of the **Projects** list in the sidebar when you start chatting (sending a message) in either a new or existing session within that project, and persists the order in `localStorage` (`mint_project_order`).
  - Clicking/browsing sessions without sending a message no longer shifts project positions unexpectedly, and manual drag-to-reorder remains supported.
  - Added fallback sorting by most recent session timestamp (`updatedAt` / `createdAt`) before alphabetical name ordering.

## Image Preview & Tool Panel Drag-and-Drop (Web & Desktop)
- **Preview Workspace Images Without Preloaded URL (`ArtifactPreviewPanel.tsx`)**: Fixed `"No image preview URL is available"` when clicking image filenames in `Viewed` or `Explored` activity items by loading the image via `runtimePlatform.readWorkspaceImage(filePath, sourceWorkspace)`.
- **Relative Path Resolution for Activity & Directory Items (`workspaceDrag.ts`, `AgentActivityTable.tsx`)**: Extracted `resolveWorkspaceRelativePath` to convert both `~/`-prefixed and full absolute paths inside the active workspace into relative paths, fixing `"workspace path must be relative"` when opening images from `Explored` directory listings.
- **Enable Tool Panel File Drop on Web UI (`MintDashboard.tsx`)**: Enabled `onDropWorkspaceFile` on `ToolSurfacePage` for Web UI (matching Desktop UI) so workspace files can be dragged directly into the side Tool Panel.
- **Fix Dragging `ViewedImages` Thumbnails (`ViewedImages.tsx`, `ChatMessageItem.tsx`, `ChatPanel.tsx`, `AgentActivityTable.tsx`)**: Passed `workspacePath` (`root`) and normalized paths via `resolveWorkspaceRelativePath` in `handleDragStart`, resolving `"This file is outside its source workspace."` when dragging image thumbnails into the Tool Panel.

## Provider Auth ToS Compliance & Hardening (CLI, Desktop & Web)
- **Removed Gemini CLI Credential Harvesting (`provider_auth.rs`, `commands_auth.rs`, `auth_popup.rs`, `wizard.rs`, `config.rs`, `ProviderAuthSelector.tsx`)**:
  - Removed reading and automatic fallback of `~/.gemini/oauth_creds.json` (`read_gemini_cli_credentials`, `parse_gemini_oauth_file`) to comply with Google Terms of Service.
  - Disabled `gemini` in `import_cli_credentials`, `/auth import`, `mint auth import`, TUI `/auth` popup (`i` shortcut), onboarding wizard, and Desktop/Web Settings (`ProviderAuthSelector`), keeping CLI session import scoped to OpenAI (`~/.codex/auth.json`).
  - Clarified **Google Account (OAuth)** mode as BYO Google Cloud OAuth (`GEMINI_OAUTH_CLIENT_ID`) targeting the public Gemini API, while preserving full support for official CLI Bridges (`agy`, `gemini`, `claude`, `codex`) and OpenAI Codex OAuth.

## Version Bump to `v1.18.2` (Workspace-Wide)
- Updated all workspace and app manifests from `1.18.1` to `1.18.2` across `Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`, `apps/mint-companion/package.json`, `apps/mint-companion/src-tauri/tauri.conf.json`, `BUILD_AND_RELEASE.md`, and CLI TUI labels (`crates/mint-cli/src/onboard/wizard.rs`, `crates/mint-cli/src/setup.rs`).
