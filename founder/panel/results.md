# Buyer panel: Mint (Mint Agent)

**0 buy · 20 pass** (0% buy) out of 20 simulated buyers. Seed 1350, so the same cards can be dealt again.

These are simulated buyers, not customers. Use this to find objections and weak spots, then confirm the big ones with real people before you spend.

## By segment

| group | buyers | buy rate |
| --- | ---: | ---: |
| Solo builder / Indie dev | 8 | 0% |
| Full-time software engineer | 8 | 0% |
| Tech lead / Privacy-bound team buyer | 4 | 0%  (thin) |

## By buying behaviour

| group | buyers | buy rate |
| --- | ---: | ---: |
| Cursor / Claude Code loyalist | 5 | 0%  (thin) |
| Reads every GitHub issue first | 2 | 0%  (thin) |
| Privacy / local-model user | 2 | 0%  (thin) |
| OSS tinkerer / Deal hunter | 4 | 0%  (thin) |
| Remote / mobile multitasker | 3 | 0%  (thin) |
| Safety-first reviewer | 4 | 0%  (thin) |

## By income

| group | buyers | buy rate |
| --- | ---: | ---: |
| $70,000 to $122,000 | 9 | 0% |
| under $70,000 | 4 | 0%  (thin) |
| $122,000 and up | 7 | 0%  (thin) |

## Why they pass

| reason | buyers | in their words |
| --- | ---: | --- |
| habit | 5 | "I already pay $20-$30/mo for Cursor and Claude Code and my workflow works, so I am not paying $15/mo on top for an unproven agent—especially when the core CLI is free anyway." (P001) · "I already pay $20-$30/mo for Cursor and Claude Code and they fit my daily workflow. Even if I got curious about Mint's worktree isolation or diff checkpoints, I'd just test the free MIT CLI with my own API key instead of paying $15/mo for Pro." (P009) |
| trust | 5 | "I wouldn't pay $15 a month before reading the GitHub issues, checking the stars, and verifying stability—especially when the MIT-licensed CLI is free with my own keys. Putting signed desktop builds behind a paid tier also feels like a red flag since basic binary signing should be standard." (P002) · "I would just use the free MIT CLI with Ollama rather than paying $15/month for Pro, because managed model routing and a hosted relay defeat why I keep sensitive codebases local. Even though I sometimes check status from my phone, I am not comfortable routing that through a hosted service." (P003) |
| price | 4 | "I hate adding another $15/month subscription when the MIT CLI version is free and I already rely on open-source tools like Aider, Cline, and Goose. Even though setting up API keys and local Ollama models is annoying, I only check agent status from my phone occasionally and won't pay monthly just to skip a one-time config." (P004) · "On $28k a year I avoid monthly subscriptions whenever a free open-source option exists, and I can already grab the free MIT CLI or stick with Aider and Cline. The worktree isolation and approval flow sound great after getting burned before, so I might test the free CLI, not pay $15/month upfront." (P007) |
| quality | 3 | "I already pay for Cursor and Claude Code, and a brand-new tool trying to ship a CLI, desktop app, web UI, and five chat integrations at once sounds spread too thin to beat my daily driver on speed or reliability. Even if I wanted to test the git worktree isolation, the MIT CLI is free so there is no reason to pay $15/mo for Pro." (P005) · "Shipping CLI, Desktop, Web, and five chat integrations at once makes me worry the core coding agent is half-baked, and the MIT CLI is free anyway. I wouldn't pay $15/month without reading through the GitHub issues, star history, and stability complaints first." (P014) |
| need | 3 | "I can test the MIT open-source CLI with my own API keys or Ollama and get the diff review, approvals, checkpoints, and git worktree isolation I actually care about without paying. The $15/month Pro tier mostly sells hosted chat relay and managed routing, which a privacy-bound lead like me actively wants to avoid." (P010) · "The free MIT CLI already gives me Ollama support, diff approval, and worktree isolation, so I have no reason to pay $15/month for hosted chat relay or managed routing I don't want on sensitive codebases." (P013) |

## Why they buy

| reason | buyers | in their words |
| --- | ---: | --- |

## What would flip a no

- Head-to-head proof on real repos showing Mint finishes tasks faster with fewer broken edits than Claude Code, plus a free way to test the phone handoff before subscribing.
- Free signed desktop builds by default, a transparent GitHub track record showing solid stability, and a compelling hosted feature I can't already get with the free BYOK CLI.
- Shipping signed desktop binaries with the open-source release and offering a self-hosted or end-to-end encrypted option for the mobile chat relay.
- Offering a one-time license or pay-as-you-go model credits with genuinely zero-config local/cloud setup and instant Telegram/Slack handoff that actually saves me hours each week.
- Independent benchmarks or peer engineering reviews proving the core Rust agent is noticeably faster and more reliable than Claude Code, plus SOC 2 or self-hostable relay documentation for the remote handoff.
- End-to-end encrypted or self-hostable remote chat relay with clear zero-retention security documentation and signed base desktop binaries.
- A lower $5/month plan (or one-time desktop license) that includes real model routing credits without forcing me into a pricey monthly subscription.
- Ship code-signed desktop builds in the free tier by default and make Pro clearly worth $15/month on its own—such as included cloud inference or verifiable security/audit features—after the CLI proves a fast, rollback-safe diff.
- Benchmarks or a 5-minute side-by-side showing Mint landing verified multi-file diffs faster and with fewer broken edits than Claude Code.
- Org-wide approval policies, verifiable local audit logs of every diff and rollback, and signed zero-warning desktop builds licensed for a privacy-bound team without requiring hosted relays.
- If $15/mo bundled actual model usage credits, or Pro was around $5/mo just for a dead-simple hosted mobile relay for approving diffs on Telegram and Slack.
- Benchmarks or a quick side-by-side showing Mint completes tasks faster than Claude Code with zero API setup and seamless phone check-ins.

20 buyers gave all four price answers. Run founder-pricing's van_westendorp.py on the answers folder.
