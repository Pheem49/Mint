# Board Summary: Mint (Mint Agent)

**Vote:** 3 FUND IF (Offers: 5/10, Monopoly: 4/10, Product: 5/10)  
**Average Score:** 4.7 / 10

## Risks Raised by Multiple Members (Most Dangerous First)

1. **Lack of focus & no winnable beachhead (Offers, Monopoly, Product):**
   - **Product lens:** Shipping CLI/TUI, Tauri Desktop, Web UI, 7 messaging channels, native browser, Image Studio, Veo Studio, Gemini Live, and Companion simultaneously with strict feature parity dilutes craft everywhere.
   - **Monopoly lens:** Pitching broadly to "developers who want to inspect/edit local workspaces" puts Mint head-to-head in a crowded horizontal coding-agent market without a small niche to dominate first.
   - **Offers lens:** Without picking one urgent buyer segment with budget, Mint cannot craft an offer so specific and compelling that buyers feel stupid saying no.

2. **High first-five-minutes friction (Offers, Monopoly, Product):**
   - Unsigned Desktop binaries trigger macOS Gatekeeper and Windows SmartScreen warnings, and BYOK + multi-provider/Ollama configuration forces heavy upfront effort before the user experiences their first working diff.

3. **No commercial offer, moat, or distribution proof (Offers, Monopoly):**
   - Free MIT-licensed software + BYOK leaves no monetization engine, no proprietary 10x moat against month-six copycats, and no verified user count, retention, CAC, or willingness-to-pay data.

## Where the Board Disagrees
- **Messaging channels as wedge vs. distraction:** The **Monopoly lens** sees remote/async control of a local workspace via messaging apps (Telegram, LINE, WhatsApp, Slack) as a potential differentiated beachhead if narrowed to one operator segment. The **Product lens** views forcing rich interactive diff/terminal parity into 7 incompatible chat surfaces—alongside Image Studio, Veo Studio, and Companion—as the single biggest threat to core product quality.

## Merged Conditions Checklist
- [ ] **Pick one primary product & narrow beachhead buyer** (test positioning vs. existing tools in `/founder-competitors` and demand in `/founder-consumer`; cut or quarantine non-core studios/surfaces until the core loop is unmistakably great).
- [ ] **Define a concrete paid offer & defensible moat** beyond free MIT + BYOK (e.g., zero-setup managed keys/relays, team governance, signed builds, or hosted sync) and verify margins/guarantee in `/founder-cfo` and `/founder-pricing`.
- [ ] **Fix the first-five-minutes onboarding seam:** Sign Desktop binaries to eliminate OS security warnings and cut time-to-first-working-diff to minutes.
- [ ] **Replace forced cross-surface parity with intentional boundaries** so each surface only does what fits its form factor cleanly.
- [ ] **Measure real acquisition, activation, and retention** (first 100 retained/paying users, channel cost, and proof/benchmarks).

## Strongest Version of This Business
The strongest version of Mint is **not** an everything-app trying to match features across four UIs, seven messaging apps, and media studios; it is a **focused, local-first Rust workspace agent** built around what already makes the core strong—fast local execution, safe diff review, undo checkpoints, worktree isolation, and model freedom—paired with **one** high-leverage differentiator (such as effortless remote task handoff from a developer's machine). On top of an open-source core, a commercial tier should remove setup pain completely (signed binaries, zero-config managed model routing/sync, team controls, and a clear time-saved guarantee) for a specific, reachable segment of privacy-bound or remote-working developers.
