# Release Notes - Mint Agent v1.19.0

## Modular Architecture Refactoring (`mint-core` and `mint-cli`)
- **Decomposed 6 Monolithic Modules into Cohesive Submodules**: Split ~19,500 lines of large single-file modules into focused, maintainable submodules while preserving 100% public API compatibility through parent re-exports:
  - **Agent Memory (`crates/mint-core/src/agent/memory/`)**: Separated `memory.rs` into `mod.rs`, `schema.rs`, `interactions.rs`, `sessions.rs`, `facts_skills.rs`, and `tests.rs`.
  - **MCP Integration (`crates/mint-core/src/integrations/mcp/`)**: Separated `mcp.rs` into `mod.rs`, `config_store.rs`, `registry.rs`, `session.rs`, and `tests.rs`.
  - **Shared Slash Engine (`crates/mint-core/src/slash/`)**: Extracted `commands_session.rs`, `commands_model.rs`, `commands_integrations.rs`, and `tests.rs` out of `mod.rs`.
  - **Agent Orchestration (`crates/mint-core/src/orchestration/`)**: Extracted `request_builder.rs`, `stream_retry.rs`, and `agent_loop.rs` out of `mod.rs`.
  - **Interactive CLI Slash Commands (`crates/mint-cli/src/interactive/slash_commands/`)**: Separated `slash_commands.rs` into `mod.rs`, `companion.rs`, `branch_plan.rs`, `mcp_ui.rs`, `handlers.rs`, and `tests.rs`.
  - **Onboarding Wizard (`crates/mint-cli/src/onboard/`)**: Separated `onboard.rs` into `mod.rs`, `wizard.rs`, `providers.rs`, `prompts.rs`, and `tests.rs`.

## Version Bump to `v1.19.0` (Workspace-Wide)
- **Unified Package & App Metadata**: Updated all workspace and app manifests from `1.18.0` to `1.19.0` across `Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`, `apps/mint-companion/package.json`, `apps/mint-companion/src-tauri/tauri.conf.json`, and `BUILD_AND_RELEASE.md`.
- **CLI TUI Version Labels**: Updated displayed version strings to `Mint v1.19.0` in `crates/mint-cli/src/onboard/wizard.rs` and `crates/mint-cli/src/setup.rs`.
