# Release Notes - Mint Agent v1.18.1

## Modular Architecture Refactoring (`mint-core` and `mint-cli`)
- **Decomposed 6 Monolithic Modules into Cohesive Submodules**: Split ~19,500 lines of large single-file modules into focused, maintainable submodules while preserving 100% public API compatibility through parent re-exports:
  - **Agent Memory (`crates/mint-core/src/agent/memory/`)**: Separated `memory.rs` into `mod.rs`, `schema.rs`, `interactions.rs`, `sessions.rs`, `facts_skills.rs`, and `tests.rs`.
  - **MCP Integration (`crates/mint-core/src/integrations/mcp/`)**: Separated `mcp.rs` into `mod.rs`, `config_store.rs`, `registry.rs`, `session.rs`, and `tests.rs`.
  - **Shared Slash Engine (`crates/mint-core/src/slash/`)**: Extracted `commands_session.rs`, `commands_model.rs`, `commands_integrations.rs`, and `tests.rs` out of `mod.rs`.
  - **Agent Orchestration (`crates/mint-core/src/orchestration/`)**: Extracted `request_builder.rs`, `stream_retry.rs`, and `agent_loop.rs` out of `mod.rs`.
  - **Interactive CLI Slash Commands (`crates/mint-cli/src/interactive/slash_commands/`)**: Separated `slash_commands.rs` into `mod.rs`, `companion.rs`, `branch_plan.rs`, `mcp_ui.rs`, `handlers.rs`, and `tests.rs`.
  - **Onboarding Wizard (`crates/mint-cli/src/onboard/`)**: Separated `onboard.rs` into `mod.rs`, `wizard.rs`, `providers.rs`, `prompts.rs`, and `tests.rs`.

## Version Bump to `v1.18.1` (Workspace-Wide)
- **Unified Package & App Metadata**: Updated all workspace and app manifests from `1.18.0` to `1.18.1` across `Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`, `apps/mint-companion/package.json`, `apps/mint-companion/src-tauri/tauri.conf.json`, and `BUILD_AND_RELEASE.md`.
- **CLI TUI Version Labels**: Updated displayed version strings to `Mint v1.18.1` in `crates/mint-cli/src/onboard/wizard.rs` and `crates/mint-cli/src/setup.rs`.

## Small Local Models & Custom Ollama Modelfile Support
- **Ollama Modelfile Metadata Inspector (`crates/mint-core/src/agent/chat/ollama.rs`)**: Automatically inspects local Ollama model manifests (`~/.ollama/models/manifests` and referenced layer blobs) to detect custom `SYSTEM` blocks, `PARAMETER num_ctx`, `PARAMETER temperature`, and parameter counts (`parameter_size_millions`).
- **Preserve Custom Modelfile Personas (`ollama.rs`, `prompts/chat.rs`, `request_builder.rs`)**: Fixed an issue where Mint unconditionally injected `"You are Mint..."` and `[Active Environment Context]` into the `system` role, overwriting custom `SYSTEM` prompts defined in Ollama `Modelfile`s (e.g., `luna:270m`). Empty system instructions now omit `{ "role": "system" }` completely.
- **Modern Harness Session Isolation & On-Demand `memory_recall` (`request_builder.rs`, `agent_loop.rs`, `memory_skill.rs`, `tools/misc.rs`, `interactions.rs`)**:
  - Removed automatic per-turn injection of cross-session `Remembered facts:` and `Possibly relevant earlier messages:` from user turns across all providers in both Chat and Agent modes. Each chat session now starts as an isolated clean slate seeing only its own conversation history, eliminating cross-topic context poisoning and saving 500–1,500+ input tokens per turn.
  - Kept compact static `User Profile Information` (`User Name` and `User Preferences`) exclusively in the static system prompt (for standard models) so provider KV/Prompt Caches remain 100% valid across turns.
  - Upgraded the `memory_recall` tool (`execute_memory_recall_with_store` + `recall_interactions_global`) to search long-term remembered facts (`facts` table via keyword + semantic ranking), current and cross-session conversation history (SQLite FTS5 BM25 + full Unicode/Thai substring fallback), and learned skills on demand.
- **Prevent Background LLM Loops & Linked-Folder False Positives (`memory_skill.rs`, `linked_folders.rs`, `linked_folders/index.rs`)**:
  - Added `looks_profile_worthy` and small-model guards to `spawn_auto_memory_update` and `spawn_linked_folder_note` so casual greetings (`"hi"`, `"what you name"`) and `<1.5B` local models do not trigger runaway background JSON extraction calls that block Ollama's single-slot queue.
  - Bounded `num_predict` / `max_tokens` on Ollama and background extraction requests so generation loops cannot run to 32,768+ tokens.
  - Tightened `linked_folders::index::search` evidence thresholds (`chunk_score_with_evidence`) to require lexical/trigram overlap or filename matches, eliminating single-bucket hash collisions on short queries.

