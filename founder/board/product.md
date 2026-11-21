# Product lens
Score: 5 | Vote: FUND IF

## What is strong
- **Craft in the core safety and trust model:** The Rust backend paired with diff review, undo checkpoints, worktree task isolation, and mandatory user approval for code edits and risky actions shows real care for the parts of a coding agent that earn developer trust.
- **Local-first control:** Supporting both local models (Ollama / OpenAI-compatible servers) and cloud APIs gives developers ownership over their workspace and model choice rather than locking them into a single hosted vendor.
- **Tangible, end-to-end workspace primitives:** Having a terminal dock, native browser, scheduled/cron tasks, and background tasks inside one local system reduces context-switching when those primitives work together cleanly.

## What would kill it (the top 3, most dangerous first)
1. **Severe lack of focus ("everything" instead of "one thing"):** From the Product lens, trying to ship a full-screen CLI/TUI, a Tauri Desktop app, a Web UI, seven messaging channels (Telegram, Discord, Slack, LINE, WhatsApp, Signal, Email), a native browser, Image Studio, Veo Studio, Gemini Live voice, and a Companion app simultaneously dilutes craft everywhere. Maintaining feature parity across all of these turns every improvement into a multi-surface tax rather than making one workflow extraordinary.
2. **A broken first-five-minutes seam:** Desktop binaries are currently unsigned, which means macOS and Windows users hit OS security warnings before they ever see the app. Combined with Bring-Your-Own-Key (BYOK) setup across multiple cloud or local providers, a new user has to clear multiple trust and configuration hurdles before experiencing a single "wow" moment.
3. **Jagged seams between incompatible form factors:** An interactive diff review, terminal dock, or live voice/video studio does not translate cleanly to LINE, Email, or SMS-style chat threads. Forcing parity across rich local GUIs, a terminal TUI, and asynchronous messaging apps guarantees awkward compromises at the handoffs.

## The questions I would ask the founder
- **What is the one thing Mint does better than anything else, in one sentence?** If you had to strip away 80% of the feature list tomorrow, what single core loop stays?
- **What would you cut first?** Why are Image Studio, Veo Studio, a Companion app, and seven messaging integrations part of a local-first coding agent right now?
- **What does the first five minutes feel like for a brand-new developer?** How do you get them from download to their first trusted, completed task without hitting unsigned-binary warnings or manual API-key hunting?
- **Where do the seams break today?** Which interface (TUI, Desktop, Web, or messaging) actually delivers the complete experience, and which ones are dragging down quality to maintain parity?
- **Open data questions for other lenses:** We have no verified user count, retention, or activation data showing which interface or capability real developers actually use vs. ignore (see `/founder-consumer`), no structured comparison of how focused coding-agent competitors position their core loop (see `/founder-competitors`), and no commercial pricing or cost structure for code-signing, distribution, or future paid tiers (see `/founder-cfo`).

## If FUND IF: the conditions
1. **Declare one primary product and cut or quarantine the rest:** Pick the single core experience (e.g., the local-first coding agent in TUI + Desktop) and demote non-core studios (Image Studio, Veo Studio, Companion app) and low-leverage messaging channels until the core loop is unmistakably great.
2. **Fix the first-five-minutes experience end to end:** Ship signed Desktop binaries so OS Gatekeeper/SmartScreen warnings disappear, and design an effortless onboarding path from install to first successful workspace edit.
3. **Replace strict multi-interface parity with intentional boundaries:** Stop forcing identical features into incompatible surfaces (like rich diff/terminal workflows inside chat apps); let each supported surface do only what fits its form factor cleanly.
4. **Validate the core loop with real users:** Run `/founder-consumer` to test which single workflow and interface actually drives retention and willingness to adopt before expanding the surface area again.
