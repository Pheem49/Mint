# Release Notes - Mint Agent v1.18.3

Dynamic account-aware model discovery across OpenAI Codex OAuth/CLI, Anthropic Claude Code CLI, and Google Gemini OAuth — synced across CLI TUI, Desktop UI, and Web UI.

---

## Dynamic Provider Model Discovery (CLI, Desktop & Web)
- **Live OpenAI ChatGPT / Codex Model Discovery (`models.rs`, `openai.rs`, `config.rs`, `models.ts`)**:
  - Added `fetch_openai_codex_models_cached()` querying `chatgpt.com/backend-api/codex/models?client_version=99.0.0` (10-minute per-account cache + static fallback) and filtering `visibility == "list"` ordered by `priority`, so Free, Plus, and Pro accounts only see models they can actually invoke (e.g. `gpt-6-luna`, `gpt-5.6-luna`).
  - Added `gpt-6` family support (`272K` context window, native reasoning effort, and updated default Codex OAuth fallback to `gpt-6-luna`).
- **Live Claude Code CLI Model Discovery (`models.rs`, `config.rs`, `models.ts`)**:
  - Added `fetch_claude_cli_models_cached()` using the official `claude -p --input-format stream-json --output-format stream-json --verbose` `initialize` control request (zero tokens consumed, no `~/.claude/` credential access, 10-minute cache + fallback) to discover the latest models installed in Claude Code CLI (e.g. `claude-opus-5-5`, `claude-fable-5-1`, `claude-sonnet-5-5`, `claude-haiku-4-5-20251001`).
  - Added native thinking support for `fable-5` models across Rust core and Desktop/Web UI.
- **Live Google Gemini OAuth Model Discovery (`model_fetcher.rs`, `models.rs`)**:
  - Added `fetch_gemini_models_oauth()` to query `generativelanguage.googleapis.com/v1beta/models?pageSize=100` with the active Google OAuth `Bearer` token (including automatic 401 refresh and per-account caching), bringing full live model discovery parity to all three Gemini auth modes (API Key, Google Account OAuth, and `agy` / Gemini CLI).
- **Prevent Browser Password-Manager Autofill in Settings (`SettingsWindow.tsx`, `ApiKeyInput.tsx`, `ProviderAuthSelector.tsx`)**:
  - Added `type="search"` + `autoComplete="off"` on the Settings navigation search box and `autoComplete="new-password"` + password-manager ignore attributes on API Key and OAuth Client Secret inputs so browsers no longer autofill saved email/passwords into Settings fields.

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
