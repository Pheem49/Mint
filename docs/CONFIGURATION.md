# Configuration, safety and privacy

[← Back to Mint](../README.md)

## Configuration

Mint stores its local configuration in the platform config directory:

| Platform | Typical path |
| --- | --- |
| Linux | `~/.config/mint/mint-config.json` |
| macOS | `~/Library/Application Support/mint/mint-config.json` |
| Windows | `%APPDATA%\mint\mint-config.json` |

Create and inspect the configuration:

```bash
npm run cli -- config init
npm run cli -- config path
npm run cli -- config show
npm run cli -- config doctor
```

Configuration covers provider credentials, model preferences, browser context,
voice and TTS, proactive suggestions, headless tasks, updates, workflows, MCP
servers, and optional integrations such as Calendar, Gmail, Notion, Telegram,
Discord, Slack, LINE, WhatsApp, Google Search, and Brave Search.

### Ollama tool calling

Mint drives Ollama through native `/api/chat` tool calling when the model family
is known to support it (Llama 3.1+/4, Qwen2+/3/QwQ, Mistral/Mixtral, Gemma 4,
Granite 3–4, Command-R/A, Hermes 3, gpt-oss, DeepSeek V3, Phi-4-mini, and others
— see `OLLAMA_NATIVE_TOOL_MODEL_PREFIXES` in
`crates/mint-core/src/system/config.rs`). Anything else falls back to a less
reliable prompt-based JSON mode and warns once per run.

Check a specific model with `ollama show <model>` (look for `tools` under
**Capabilities**) or browse [`ollama.com/search?c=tools`](https://ollama.com/search?c=tools).
Force the JSON fallback regardless of model with `"forceJsonPromptMode": true` in
the config.

The optional browser smart-context helper can provide active-tab context from:

```text
http://127.0.0.1:3212/context
```

Browser automation is headless-only. Agents run headless Chrome through `run_shell`, and `mint browser run` starts a managed headless browser on a dynamic loopback port with a temporary profile. Set `browserExecutable` to choose a specific Chromium-based binary. See [Headless Browser](HEADLESS_BROWSER.md).

## Provider Authentication & Terms of Service

Mint supports three provider authentication methods — **API Key**, **OAuth**, and **CLI Bridge** — configurable via **Settings → General**, `/auth` (TUI / Desktop / Web), or `mint auth` in the terminal:

| Provider | Auth Mode | Chat / Streaming | Auth Controls & Quota | Live Model Discovery |
| --- | --- | --- | --- | --- |
| **Google Gemini** | API Key | `generativelanguage.googleapis.com` (`x-goog-api-key`) | Test Connection | Live via `/v1beta/models?key=...` |
| **Google Gemini** | Google Account (OAuth) | `generativelanguage.googleapis.com` (`Bearer` + 401 auto-refresh) | BYO `GEMINI_OAUTH_CLIENT_ID` PKCE, manual fallback, refresh, remote revoke | Live via `/v1beta/models` (`Bearer` + 401 auto-refresh) |
| **Google Gemini** | `agy` / Gemini CLI | `agy` or `gemini` CLI (`--output-format stream-json`, live tools, inline diffs, thoughts, images) | Binary detection + live quota via `agy usage --json` | Live via `agy models` (`gemini` CLI uses presets) |
| **OpenAI** | API Key | `api.openai.com/v1` | Test Connection | Live via `api.openai.com/v1/models` |
| **OpenAI** | Codex CLI | `codex exec --json` (live tools, diffs, reasoning) | Binary detection + live quota via official `codex app-server` (`account/rateLimits/read`) — never reads `~/.codex/auth.json` | Live via official `codex app-server` (`model/list`) + fallback presets |
| **Anthropic Claude** | API Key | `api.anthropic.com/v1/messages` | Test Connection | Live via `api.anthropic.com/v1/models` |
| **Anthropic Claude** | Claude Code CLI | `claude -p --output-format stream-json` (live tools, diffs, thinking) | Binary detection (never reads `~/.claude/` credentials) | Live via official `stream-json` `initialize` (0 tokens) + fallback presets |

### Token storage & revocation

- OAuth tokens minted by Mint (Google Account OAuth using your own `GEMINI_OAUTH_CLIENT_ID`) are stored locally in `provider-auth.json` inside the Mint config directory (e.g. `~/.config/mint/provider-auth.json`), created with `0600` permissions on Unix.
- Use `/auth logout gemini` or `mint auth logout gemini` (or **Disconnect** in Settings) to remove stored sessions and call Google's revocation endpoint (`oauth2.googleapis.com/revoke`) on a best-effort basis.
- To use **Google Account (OAuth)** for Gemini, create a **Desktop app** OAuth 2.0 Client ID in your own Google Cloud project with the **Generative Language API** enabled, then configure `GEMINI_OAUTH_CLIENT_ID` (and `GEMINI_OAUTH_CLIENT_SECRET` if required) via environment variables or **Settings → General**. You may optionally override the default OAuth scopes via `GEMINI_OAUTH_SCOPES`.

### Terms of Service & acceptable use

- **No CLI credential harvesting or undocumented web endpoints:** To comply with OpenAI, Google, and Anthropic Terms of Service, Mint does **not** read, import, or fall back to `~/.codex/auth.json`, `~/.gemini/oauth_creds.json`, or `~/.claude/` credentials, and does not embed third-party CLI OAuth client IDs or call undocumented consumer web endpoints (`chatgpt.com/backend-api/*`).
- **Official CLI Bridges & Live Quota:** `agy`, `gemini`, `codex`, and `claude` CLI modes execute your locally installed, unmodified official binaries using their documented headless JSON / JSON-RPC flags (with a unified 6-second timeout guard on metadata and quota probes). Live subscription quota bars in `/usage` are displayed only for CLIs that provide an official non-interactive quota interface (`agy usage --json` and `codex app-server` `account/rateLimits/read`), while historical token and estimated cost analytics (`/usage stats`) cover all providers. CLI Bridges are intended strictly for personal local use under your own authenticated session.
- **Personal vs. multi-user / commercial deployments:** Do not pool, share, proxy, or resell consumer subscription plans (ChatGPT Plus/Pro, Claude Pro/Max, or Antigravity/Gemini consumer tiers) across multiple end users. For hosted, multi-user, or commercial workflows, use standard pay-as-you-go **API keys** (or require each user to authenticate with their own credentials).

## Webhook Integrations

LINE and WhatsApp webhook listeners bind to localhost by default. Read
[`docs/WEBHOOK_FORWARDING.md`](WEBHOOK_FORWARDING.md) before exposing them
through a TLS tunnel.

## Safety And Privacy

Mint keeps high-risk behavior behind explicit policy checks:

- Shell commands are evaluated before execution, then run inside an OS-level
  sandbox by default (bubblewrap on Linux, Seatbelt on macOS —
  `sandboxMode`). Subagents can additionally be isolated in a per-session
  Docker container (`sandboxBackend: "docker"`).
- Code edits and update installation require approval.
- Sensitive directories such as `.ssh`, `.gnupg`, and Mint's own config
  directory are protected by default.
- Sensitive filenames such as `.env` and private key files are blocked from
  routine workspace access.
- LINE and WhatsApp webhook services listen locally unless you intentionally
  forward them.
- Every messaging bridge (Telegram, Discord, Slack, LINE, WhatsApp, Signal,
  Email) locks itself to a single owner: the first sender it ever hears from
  is claimed as that owner, and every other sender is silently ignored from
  then on. To hand a bridge to a different sender, clear its stored owner id
  (e.g. `mint config set telegramOwnerChatId ""`) before they message it.
- The local API server (`mint api`, `mint web`, `mint gateway start
  --api-port`) is open by default, matching the assumption that it's only
  reached from localhost or your own desktop/web frontend. If you expose the
  port on a VPS, set `apiAuthToken` (`mint config set apiAuthToken
  "<secret>"`) to require every request to carry `Authorization: Bearer
  <token>` — and still prefer an SSH tunnel or Tailscale over opening the
  port publicly regardless. See [Running Mint 24/7 on a VPS](GATEWAY.md#running-mint-247-on-a-vps-headless-gateway).

Review the generated command or edit preview before approving an action.
