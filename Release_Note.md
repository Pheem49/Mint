# Release Notes - Mint Agent v1.19.1

Meet **Mintlet** (Mint's new character and app icon), realtime **Live** voice calls with Gemini Live and MCP tools, smarter approval modes with remembered command patterns, tighter Desktop chat-to-terminal and side-panel Files/Review workflows, live terminal progress across Web and Desktop, plus smaller standalone CLI downloads with `mint web` built in.

Coming from v1.18 or earlier? Read the [v1.19.0 release notes](https://github.com/Entropy-Worlds/Mint/releases/tag/v1.19.0) first, including its upgrade notes.

---

## 🔧 Improvements
- **Live:** realtime voice is now a feature of its own, called **Live**, with **Gemini Live** as its first mode. Saved settings carry over unchanged (`media/live/`, `shared/live/`, `AudioTab.tsx`).
- **Longer Live calls:** when Google renews a connection or the network drops, the call reconnects and continues the conversation instead of ending. Long calls are also no longer cut off at the audio session limit (`media/live/gemini/mod.rs`).
- **Talk while Mint works:** a tool or a pending approval no longer freezes a Live call. You can keep talking or change your mind; a withdrawn request is cancelled and its approval card closes. The call shows which tool is running, when it needs approval, and when it is reconnecting (`media/live/tools.rs`, `useLiveSession.ts`, `LiveOverlay.tsx`).
- **Meet Mintlet:** Mint now has a character, a leaf with a `>_` face. It greets you on the empty chat in the **Full-Screen TUI** (where it replaces the rotating M), **Web UI and Desktop UI**, where it also winks at you from the sign-in screen; click it for a reaction. The static Mintlet mark also replaces the old leaf as the app logo, favicon, and desktop bundle icons across **Web UI** and **Desktop UI**. The artwork is in `assets/characters/mintlet/` (`watermark.rs`, `Mintlet.tsx`, `assets/icon.png`, `src/renderer/public/assets/icon*.png`, `src-tauri/icons/`).
- **Smaller CLI downloads:** prebuilt binaries now ship as `.tar.gz` (Linux, macOS) or `.zip` (Windows), about 60% smaller. The install commands are unchanged (`release.yml`, `install.sh`, `install.ps1`).
- **MCP in Live:** Live now knows which MCP servers are connected, reads a short overview of their tools instead of every full definition, and sees the images that tools return. Reading a server's tools is approved once per call; using them still asks (`media/live/mcp.rs`, `media/live/tools.rs`, `media/live/gemini/`).
- **Quicker screenshots (Mint Desktop):** the capture button now takes the screenshot at once. Press Enter to attach all of it, or drag across it to attach only that part (`ScreenCaptureDialog.tsx`).
- **Voice typing in Spotlight (Mint Desktop):** the microphone button writes what you say into the box, so you can check it before pressing Enter. Esc cancels, and leaving Spotlight closes the microphone (`SpotlightWindow.tsx`, `spotlight.css`).
- **Voice typing with any chat provider (Mint Desktop and CLI):** when the selected provider can't take audio, including Gemini and OpenAI through their CLIs, the recording is transcribed by Google Gemini with your Gemini API key. Settings → Audio & Voice says so (`mic_transcribe.rs`, `AudioTab.tsx`).
- **Live progress across surfaces:** a turn running in the terminal now shows its tools and thoughts in **Web UI and Desktop UI** while it runs, instead of only "Mint is responding…". If it is closed midway, the finished steps stay and the turn is marked interrupted (`orchestration/types.rs`, `memory/interactions.rs`, `shared/conversation/lifecycle.ts`, `ChatMessageItem.tsx`).
- **Screenshots from CLI providers appear in the chat:** when Claude, Codex, Antigravity or OpenCode captures a page with its own browser, Mint now shows the picture in **Web UI and Desktop UI**, and its saved location in the CLI. Previously only images the provider reopened were shown (`orchestration/external_images.rs`, `chat/cli_bridge/parser.rs`, `prompts/agent.rs`).
- **Web UI and Desktop UI:** every image from Mint, whether captured, viewed or returned by an MCP tool, now uses one card: click to open it in Tools, drag it, or download it by name, with its size and dimensions (`ViewedImages.tsx`, `McpToolResults.tsx`, `viewedImages.ts`).
- **Tidier message box (Web and Desktop):** the send button is quiet until there is something to send, and Send, Add to queue and Stop share one style. The row under the box now adapts when side panels narrow it, instead of overlapping (`composer-send.css`, `ComposerPills.tsx`, `ChatPanel.tsx`).
- **Clearer Review (Web and Desktop):** only lines that changed are red or green, with their real line numbers and the unchanged lines between edits counted. The page is laid out like Files, with two rows above the code; in a narrow panel the file list opens over the code (`git/diff.rs`, `CodeReviewPage.tsx`, `reviewDiff.ts`, `code-review.css`).
- **Files list no longer covered (Desktop and Web):** in a narrow panel the open file hid the left edge of the file list (`tool-surfaces.css`).
- **Clearer Code sessions (Web and Desktop):** each session shows its title first and once, with its branch, turns and ID below. Copying the resume command, renaming and deleting appear when you point at a row, and rows open from the keyboard. The sidebar now fills in only the page you are on (`CliSessionsView.tsx`, `code-sessions.css`, `DashboardSidebar.tsx`).
- **Rounded window corners (Mint Desktop):** the Studio theme no longer fills the area outside the rounded corners with black (`src/index.css`, `app-shell.css`).
- **Fewer approval prompts:** commands that only read the workspace (`ls`, `git status`) no longer ask. An approval can be remembered as a pattern such as `npm test *`, for this chat or this project, and never covers what is chained to it: `npm test && rm x` still asks. Choose **Ask first**, **Accept edits** or **Auto** with Shift+Tab (which also steps through Plan) or `/approvals` in the CLI, or from the Approvals button beside the mode menu and Settings → Automation in Web and Desktop. "Don't ask in the sandbox" runs commands confined to the workspace, without network, for Claude CLI and, on Linux, Mint's own commands. Deleting and pushing always ask, unless you wrote a rule for them yourself. The old "Always allow for this session" button, which allowed everything until the reply ended, is now only in Live (`agent/approval_policy.rs`, `approval_policy/`, `system/shell.rs`, `ApprovalCard.tsx`, `ApprovalModeSelector.tsx`, `AutomationTab.tsx`).
- **Remember more commands:** a `*` in a file name or search text no longer hides the "don't ask again" choices, and `flatpak` is remembered by what it does, so allowing `flatpak ps` never allows installing or removing apps. When a command can't be remembered, the prompt says why, in the CLI, Web and Desktop (`agent/approval_policy.rs`, `approval_policy/commands.rs`, `approval_prompts.rs`, `ApprovalCard.tsx`).
- **Chat and terminal work together (Desktop):** shell code in a reply has a Run button that types it into a terminal beside the chat, in a free terminal of the same workspace or a new one. Its output appears live under the code block. Mint can also read your open terminals when you refer to them, with every AI provider; each read shows in the activity list, and chats from messaging apps or the web cannot do it (`shared/terminal/commandRuns.ts`, `TerminalDock.tsx`, `ChatCodeBlock.tsx`, `native/terminal.rs`, `system/user_terminals.rs`).
- **One list for everything that is running:** Background tasks now shows any command that takes longer than 5 seconds, whether Mint, Claude, Codex or Antigravity runs it, and each can be stopped without ending the reply. OpenCode's commands appear once they finish. Servers and long builds that a CLI provider needs to keep running are handed to Mint, so they stay up after the reply (`system/bg_shell/foreground.rs`, `chat/cli_bridge/jobs.rs`, `prompts/agent.rs`).
- **Clearer Background tasks:** tasks have a readable title, are grouped into Running and Finished, and open in place to show the command and its output; finished ones can be cleared at once. `/shells` uses the same grouping in the CLI, Web and Desktop (`BackgroundTerminals.tsx`, `slash_commands/handlers.rs`, `bg_shell.rs`).
- **Faster MCP tools with CLI providers:** Mint reads a server's tool definitions once per chat instead of asking the model to repeat its command for every tool on every message, and no longer nudges the model into empty native tool calls or needless screenshots (`orchestration/mcp_review.rs`, `tools/plugins_mcp.rs`, `prompts/agent.rs`).

## 🧹 Removed
- **Mint Desktop:** three unfinished features that had no way to use them from the app: screen-watching suggestions, Smart Context (active window and selected text, with its `/api/smart-context` route), and volume, brightness, minimize and power actions. Opening links and apps from Spotlight is unchanged (`background/proactive.rs`, `native/system.rs`, `native/actions.rs`, `status_health.rs`).
- **Live translate (Mint Desktop):** the overlay that kept translating a region of the screen, with its `Alt+Shift+L` shortcut. To translate something on screen, attach a screenshot and ask (`ScreenPicker.tsx`, `native/capture.rs`).
- **Web UI:** the screen capture button. Attach or paste an image instead; the button stays in Mint Desktop (`ChatPanel.tsx`, `MintDashboard.tsx`).

## 🐛 Fixes
- **Live calls:** the call shows "Listening" as soon as it is ready instead of "Thinking" until the first reply, pausing the microphone mid-sentence no longer leaves Mint waiting for the rest, and an error keeps its reason instead of "Live connection closed" (`useLiveSession.ts`, `shared/live/session.ts`).
- **Desktop UI:** workspace files now open as a Files tab in the right panel, beside the chat, instead of a separate page. Files and previews share the same tabs, the panel reopens on the last tool used, `+` lists every tool, and browsing files no longer turns on Agent mode (`MintDashboard.tsx`, `ToolSurfacePage.tsx`, `WorkspacePanel.tsx`).
- **Desktop UI:** the Files tab shows the open file with the file list on its right, so you can go through pictures or code by clicking or with the arrow keys without piling up tabs. The list has a filter box, can be resized or hidden, and right-click → Open in new tab keeps a file in its own tab (`FilesSurface.tsx`, `WorkspacePanel.tsx`, `MintDashboard.tsx`).
- **UI:** the tools panel has fewer frames and buttons: a file has one header row with its path, views and a `…` menu, code fills the page, tabs are flat, and the file list has a single row for its filter and actions. CSV, log and text files are no longer colored like code (`ArtifactPreviewPanel.tsx`, `MoreMenu.tsx`, `ToolSurfacePage.tsx`, `syntaxHighlight.tsx`).
- **Desktop UI and Web UI:** editing a file in the viewer now saves it, with the Save button or `Ctrl+S`. Unsaved edits are marked with a dot and stay when you switch files or tabs. If the file changed on disk meanwhile, Mint asks which version to keep, and Desktop's Edit > Undo can take a save back. HTML and SVG files can be edited too, and the caret lines up with the text (`FileEditor.tsx`, `fileDrafts.ts`, `ArtifactPreviewPanel.tsx`, `workspace.rs`).
- **Desktop UI:** the chat moves once when the tools panel opens, not again for every file. The Files tab keeps an empty place for the file, and the panel opens wide enough for it until you resize it yourself (`FilesSurface.tsx`, `MintDashboard.tsx`).
- **Desktop UI:** hiding the tools panel no longer stops its terminals; they run until their tab is closed (`MintDashboard.tsx`, `ToolSurfacePage.tsx`).
- **Desktop UI:** the tools panel is much faster with long files and large folders: only visible rows are drawn, code is colored as it is reached, and resizing no longer redraws the whole app. Its shadow is gone too (`WorkspacePanel.tsx`, `LongCode.tsx`, `ToolSurfacePage.tsx`).
- **Workspace:** folders list up to 5,000 entries instead of 400, and say how many more there are (`workspace.rs`).
- **Desktop UI:** the shortcuts shown in the Tools menu now work, also while typing a message: `Ctrl+P` files, `Ctrl+T` browser, `Ctrl+Shift+G` review, ``Ctrl+Shift+` `` new terminal (`DesktopTitlebar.tsx`).
- **Desktop UI:** a calmer title bar. The Back and Forward arrows dim when there is nowhere to go, the Tools button matches its neighbours, window buttons show their circle on hover, and the duplicate Workspace button is gone; Workspace stays in the sidebar (`DesktopTitlebar.tsx`, `historyPosition.ts`).
- **Desktop UI:** the sign-in and loading screens now have the title bar, so the window can be moved, resized, minimized and closed before signing in (`AuthGate.tsx`, `DesktopWindow.tsx`).
- **Web UI and Desktop UI:** Skills, MCP servers, Scheduled tasks, Linked folders and Code hub no longer slide under the sidebar in windows narrower than about 1,700px (`app-shell.css`).
- **Spotlight (Mint Desktop):** it now takes the keyboard as soon as it opens, and closes with Esc, `Alt+Space`, its `esc` button or a click anywhere else. It also has a new look, opens in the upper middle of the current screen, and no longer shows a dark box around it in the Studio theme (`native/windows.rs`, `SpotlightWindow.tsx`, `spotlight.css`).
- **Silent Live calls on Bluetooth (Linux):** Mint Desktop now plays Live replies through PipeWire when it is available, so they are heard on Bluetooth headphones instead of the call running silently (`src-tauri/src/app/lifecycle.rs`).
- **Plan checklist on every surface:** a finished plan folds with its turn and leaves a count such as `📋 5/5`; a plan with open or failed tasks stays in view above the reply, and no longer splits the folded tools in the TUI (`chat_tui/state.rs`, `AgentActivityDrawer.tsx`, `PlanChecklistWidget.tsx`).
- **Claude CLI turns end when the answer is ready:** a slow command that Claude had moved to the background, such as a search through a mounted cloud drive, no longer keeps Mint "thinking" and no longer replaces the full answer with a shorter follow-up. Commands now stop at their time limit instead of moving to the background, and anything still running when the answer arrives is closed (`chat/cli_bridge/mod.rs`).
- A server left running on purpose no longer adds "Completion: blocked" to the reply (`orchestration/reliability.rs`).
- **Full-Screen TUI:** all tool activity folds under `Worked for …` when a turn ends. MCP discovery, device and image lines used to stay outside and keep earlier tools unfolded; warnings are counted on the folded line (`agent.rs`, `chat_tui/state.rs`).
- MCP tool definitions now reach a resumed Claude, Codex, Antigravity or OpenCode session. Previously Mint said they were loaded without sending them, so the model had to guess the arguments (`orchestration/agent_loop.rs`).
- `mint web` works from the prebuilt CLI binary, which previously shipped without the web UI. npm installs were not affected (`release.yml`, `crates/mint-cli/build.rs`, `package.json`).
- **Web UI and Desktop UI:** the bundled Inter, Noto Sans Thai and IBM Plex Sans Thai fonts load again instead of falling back to system fonts (`src/renderer/public/fonts`).
- **Web UI and Desktop UI:** loading spinners in the tool details table and Veo Studio, and the Veo placeholder shimmer, now move (`chat.css`, `veo-studio.css`).
- **Web UI and Desktop UI:** choosing the Inter font in Settings is kept after a restart instead of returning to the default (`shared/constants/config.ts`).
- **Web UI and Desktop UI:** the default font is now the system font (`Default · System` in Settings). A saved previous default, IBM Plex Sans Thai, moves to it once and can be chosen again (`config.ts`, `ThemeTab.tsx`, `fonts.css`).
- **Web UI and Desktop UI:** Cantarell is a new font choice in Settings, bundled with the app and paired with Noto Sans Thai for Thai text (`ThemeTab.tsx`, `shared/fonts.css`). The chosen font now applies to the whole interface, including Settings (`themeManager.ts`).
- **Web UI and Desktop UI:** bold Thai text uses a real bold Noto Sans Thai instead of one drawn by the browser (`shared/fonts.css`).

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
xattr -d com.apple.quarantine ./mint                      # CLI binary, after extracting
```

Or right-click the app → **Open** → **Open**.

**Windows** — on the SmartScreen prompt: **More info** → **Run anyway**.
