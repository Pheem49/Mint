# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Developers and power users working on their own local machines who combine software development (workspace inspection, code editing, CLI/TUI sessions, code review, testing) with daily AI and media workflows (project-grouped chat, Library, Image Studio, Veo Studio, and linked folders).

## Product Purpose

Mint Agent is a local-first AI coding and personal assistant that runs on the user's machine across terminal (CLI/TUI), Desktop (Tauri v2), Web UI, and messaging integrations (Telegram, Discord, Slack, LINE, WhatsApp, Signal, Email). It enables users to inspect local workspaces, edit code, run tools and background tasks, and manage conversations and media from one unified workspace.

## Positioning

Unlike cloud-only chat wrappers, Mint runs directly against the user's local workspace and filesystem with a unified Rust backend (`mint-core` / `mint-cli`), supporting both cloud AI providers and local Ollama models (including custom Modelfiles) while enforcing explicit user approval for code edits and risky actions.

## Operating Context

- **Three primary interfaces:** Full-Screen TUI (`crates/mint-cli`), Tauri Desktop App (`src/renderer/src`), and Web UI (`src/renderer/src-web`, served via `mint-cli web` / Vite).
- **Project-centric workflow:** Conversations are organized by workspace project in the sidebar (with MRU promotion when chatting), alongside a side Tools Panel (`ToolSurfacePage`) for live file/image/code/HTML previews, Code Review, Sources, Mods, and Background Tasks.
- **Bilingual usage:** Used in both English and Thai (`Noto Sans Thai` / `Inter` fonts, bilingual prompts and UI interactions) across desktop viewports and responsive mobile web layouts.

## Capabilities and Constraints

- **Platform parity:** Shared UI components live in `src/renderer/shared/`; features and behavior must remain consistent across Web UI, Desktop UI, and CLI where applicable (while respecting genuine platform boundaries such as native local folder browsing on Desktop).
- **Approval & safety gates:** Code edits and risky actions require explicit user approval.
- **Local-first storage & API:** Web settings and workspace file/image/media previews communicate through the authenticated Local API server (`/api/*`), and workspace file paths are validated to stay relative to their source workspace.
- **Undecided / out of scope here:** No standalone marketing site or external SaaS multi-tenant billing model is established in this product record.

## Brand Commitments

- **Name & identity:** Mint / Mint Agent (`assets/icon.png`), MIT-licensed open-source project (`@pheem49/mint`).
- **Voice:** Direct, technical, practical, and transparent about local actions, approvals, and errors.

## Evidence on Hand

- Product overview and screenshots: `README.md`, `assets/Mint_WorkSpace.png`, `assets/Mint_Web.png`, `assets/Mint_CLI.png`, `assets/icon.png`
- Release history: `Release_Note.md` (currently `v1.18.2`)
- Shared UI & platform code: `src/renderer/shared/`, `src/renderer/src/`, `src/renderer/src-web/`, `crates/mint-cli/`, `crates/mint-core/`

## Product Principles

1. **Local-first control & safety:** Keep workspace execution on the user's machine and gate code edits or risky actions behind clear approvals.
2. **Cross-surface parity:** Share core logic and UI components across Desktop and Web, and keep CLI/TUI aligned so no interface becomes second-class.
3. **Precision over ornament:** Prioritize scanability, fast file/image/code inspection, and predictable interactions in operational surfaces.
4. **Honest state & errors:** Surface real workspace paths, API endpoints, loading states, and actionable errors without hiding behind generic placeholders.

## Accessibility & Inclusion

- Support both English and Thai typography cleanly across desktop and responsive mobile web viewports (`src/renderer/src-web/css/mobile.css`, `src/renderer/src-web/css/settings/mobile.css`).
- Maintain keyboard navigation, focus states, and clear contrast across dark/light themes.
