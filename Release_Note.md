# Release Notes - Mint Agent v1.19.0

Co-op multi-agent workspaces, a Markdown memory wiki, much deeper CLI bridge support (Claude, Codex, `agy`, OpenCode) and image generation without an API key, across the CLI / TUI, Desktop UI and Web UI.

---

## ⚠️ Before You Upgrade
- **Plugins and Discord Rich Presence are removed**, including `mint plugins` and `/plugins`. Use MCP servers instead. `mint gmail auth` still works.
- **ChatGPT subscription sign-in is removed.** Use OpenAI with an API key or the Codex CLI. Mint no longer reads other tools' credential files.
- **Long-term memory is now a Markdown wiki.** Existing memory is migrated once, automatically.
- **Auto is the new default image provider.** Setups on the old NanoBanana default, or on a provider with no key, move to Auto.

## ✨ New
- **Co-op:** teams of AI agents in channels and direct messages, each with its own model and permissions.
- **Memory wiki:** browse, edit, search and review what Mint remembers; works with Obsidian.
- **Images without an API key** through `agy`, with an Auto provider that picks for you.
- **Background subagents** you can watch, message and stop one at a time.
- **OpenCode** with a Zen API key or the OpenCode CLI.
- **Plan review:** read the full plan, then approve, revise or keep planning.
- **Agent questions** in one picker, including several at once.
- **Queued messages** can be sent immediately; images can be pasted while a turn runs (TUI).
- **Usage quotas** for the Claude, Codex and OpenCode CLIs.
- **Images and diagrams** open and zoom; Mermaid diagrams are redesigned and export to SVG.
- Scheduled tasks can be edited, linked folders described, and `$skill` previewed before use.

## 🔧 Improvements
- **CLI bridges:** Claude Code and Codex permission prompts appear in Mint, so Codex can now write files after approval.
- **CLI bridges:** sessions resume across turns and restarts, catch up after you switch models, and use fewer tokens.
- **Activity panel:** compact run summary and token counts on "Worked for", including cache reads in the TUI / CLI.
- **Speed:** smaller Desktop and Web bundles, less idle CPU, faster `agy` follow-ups and less typing lag in the TUI.
- **Look:** colored TUI status bar, collapsible turn activity, cleaner header and composer, rounded desktop window.

## 🐛 Fixes
- Stop / Esc now ends the running CLI process, and queued messages are kept.
- Codex no longer hangs on startup.
- Failed turns, images and videos now say why (rate limit, sign-in or the provider's error).
- Usage Analytics no longer over-counts `agy` tokens.
- Thai and other non-ASCII text no longer breaks long agent runs.
- Web: the image provider list loads, and editing an earlier message no longer brings old replies back.
- The custom wiki path setting now takes effect.
- Linux dock icon, chat header logo, overlapping chat rows, gaps in long pasted prompts and password autofill in Settings.

## 🔒 Security
- Updated Vite (remote code execution in a network-exposed dev server), `es-toolkit` and `semver`.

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
