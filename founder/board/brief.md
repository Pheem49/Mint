# Board Brief: Mint (Mint Agent)

## Idea Summary
- **Product:** Mint — a local-first AI coding agent and assistant (Rust backend + Tauri v2 Desktop + Web UI + full-screen CLI/TUI + messaging integrations).
- **Target user:** Developers who want to inspect/edit local workspaces, run tests, browse, and delegate tasks from terminal, desktop, browser, or chat apps using either cloud APIs (Gemini, OpenAI, Anthropic, OpenRouter, DeepSeek, HuggingFace) or local models (Ollama / OpenAI-compatible local servers).
- **Current business model / price:** Free, MIT-licensed open-source software (BYOK). No paid plan, hosted cloud, or team/enterprise monetization is set yet.
- **Distribution:** GitHub (`Pheem49/Mint`), `install.sh` / `install.ps1` CLI installers, and GitHub Releases for Desktop (currently unsigned binaries).

## Key Product Capabilities Observed in Repo
1. **Four interfaces with parity:** Full-screen CLI/TUI (`mint-cli`), Tauri v2 Desktop (`src/renderer/src`), Web server UI (`src/renderer/src-web`), and messaging channels (Telegram, Discord, Slack, LINE, WhatsApp, Signal, Email).
2. **Agentic workspace tools:** File editing with diff review & undo checkpoints, terminal dock, native browser, MCP server support, Mods/extensions, scheduled/cron tasks, background tasks, and worktree tasks.
3. **Multimodal & extras:** Gemini Live voice conversation, Image Studio, Veo Studio, Companion app, and local/cloud model switching with thinking/reasoning support.
4. **Safety:** Code edits and risky actions require user approval.

## Open Unknowns (Do Not Invent)
- No defined commercial pricing, target revenue, marketing budget, or customer acquisition cost yet.
- No verified user count, retention, or conversion data yet.
