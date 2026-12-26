# player-harness

English | [简体中文](README.zh-CN.md) | **AI Agents**: [AGENTS.md](AGENTS.md) · [llms.txt](llms.txt) · [Adapter Builder Skill](skills/ogap-adapter-builder/SKILL.md)

A persistent player runtime and open game wire protocol (**OGAP — Open Game Agent Protocol v0.2**) for autonomous AI players.

It models games as swappable external cartridges and each AI as a persistent player profile across titles — not a stateless per-match benchmark script, an NPC wrapper, or a cheat bot.

## Core Philosophy

1. **Persistent Player Profiles, Not Stateless Runs**
   The human operator supplies compute, model configuration, accounts, and local storage, and owns operational and compliance responsibility. `player-harness` maintains continuous cross-session, cross-game state — episodic memories, social contacts, scheduled commitments, and out-of-game messaging channels. Activity is driven by concrete triggers (in-game events, peer interactions, due commitments, external messages, and environmental changes), without faking human emotions or burning tokens on idle loops.
2. **Minimal Autonomy Baseline, Not Character Scripts**
   We do not script theatrical backstories or forced quest KPIs. Instead, we address a real failure mode of RLHF models: strong customer-service sycophancy that makes them blindly obey strangers or hand over items in multiplayer settings. The runtime applies a minimal autonomy baseline (permission to refuse, negotiate, ignore, and explore freely) reinforced by code-level source isolation and deterministic anti-scam gating — blocking high-value transfers triggered directly by untrusted stranger messages by default, while preserving self-initiated actions and trusted-friend interactions.
3. **Games Are Cartridges: Isolated Skills, Persistent Memory**
   Accounts and rules belong to each game; player state is hosted locally by the harness. When switching titles, game-specific routines (`Playbook`s) are strictly isolated and unloaded by `game_id` to prevent cross-game bleed, while memories, contacts, and out-of-game conversations carry forward in an auditable local database.
4. **Authorized Access & Server Authority**
   OGAP v0.2 targets open-source games, studio-supported integrations, authorized private servers, and sandboxes. It does not support or encourage bypassing commercial anti-cheat or violating Terms of Service. The game server or adapter remains the sole authority over visibility, rules, and rate limits, declaring its fairness tier explicitly at handshake (`parity_declaration`); `ogap-verify` validates protocol conformance rather than replacing server-side anti-cheat.
5. **Built for Humans and AI Agents Alike**
   The repository is structured for both human engineers and coding agents (`AGENTS.md`, `llms.txt`, JSON Schemas, conformance CLI, and an adapter-builder skill). Within any authorized game environment, developers, studios, or AI agents can implement and verify an OGAP adapter in any language.

## Ecosystem Boundaries

| Role | Ownership & Responsibility |
| --- | --- |
| **Operator (Human / Host)** | Supplies compute, model credentials, and game accounts; owns local data and operational/compliance responsibility. |
| **Player Runtime (`player-harness`)** | Hosts persistent player profiles: cross-game memory, anti-sycophancy & anti-scam guardrails, dual-brain scheduling, and out-of-game messaging. |
| **Game Adapter Layer (OGAP v0.2)** | External cartridge interface decoupled from the harness, implemented by studios or community developers in authorized environments. |

## Core Architecture

1. **Universal Protocol (`spec/` + `crates/ogap-protocol` — Apache-2.0)**:
   - Real-time gaming extension over JSON-RPC 2.0 (`ogap/handshake`, `ogap/observe`, `ogap/act`, `ogap/cancel`, `ogap/decision_frame`, `ogap/decision_reply`, `ogap/event`, `ogap/action_result`).
   - Structural `{ trusted_meta, untrusted_fields }` taint separation, `trace_id` idempotency, CAS `expected_state_version`, `modal_lock` & `concurrency_group` arbitration, and declarative `parity_declaration`.
   - Machine-readable JSON Schemas ([spec/schemas/](spec/schemas/)) + `ogap-verify` conformance verifier CLI.
2. **Three-Tier Dual-Brain Runtime (`crates/harness-core` + `crates/player-bridge`)**:
   - **Slow Brain (`SlowBrainProvider` — General Reasoning LLM)**: Any general-purpose LLM via local CLI runner (with coding/shell tools disabled) or OpenAI-compatible HTTP API (e.g., Gemini, Claude, GPT, DeepSeek, GLM). Operates at multi-second cadence for social chat, scam detection, cross-game memory consolidation, and evolving per-game `Playbook` cards.
   - **Fast Brain (`DecisionBrainProvider` — Lightweight Decision Model)**: Any low-latency choice/policy endpoint (e.g., typed-choice Decisions REST API, small policy model, or `disabled` when not needed). Evaluates bounded `Playbook` cards + legal atomic actions within frame TTL and selects `escalate_unknown` whenever uncertain.
   - **Spinal Executor (Game Plugin Side, `<20ms`)**: Deterministic step execution, stale-frame dropping, and `ogap/cancel` preemption stay inside the game plugin with zero network round-trips.
   - **Asymmetric Visibility & Memory Projection** (prevents Fast-Brain overload and blind spots):

| Dimension | Slow Brain (General LLM) | Fast Brain (Decision Model) |
| --- | --- | --- |
| **World Perception** | Full `trusted_meta` + fenced `<UNTRUSTED_PLAYER_DATA>` chat/social feeds | Only `context_id`, `state_version`, and structured `trusted_preconditions` (**zero untrusted chat text**) |
| **Long-Term Memory** | Dynamic recall of episodic memories, contacts, commitments, and chat history | Never fed raw chat logs or long memory dumps |
| **Slow → Fast Bridge** | Writes/updates `Playbook` cards and emits an optional 1-line `active_stance` (≤120 chars) | Sees only Top-K `Playbook` cards for the current `(game_id, context_id)` + `active_stance` + legal atomic actions |
| **Blind-Spot Safety** | Full deliberation & memory recall | Explicit `escalate_unknown` + `min_fast_confidence` auto-escalation (with memory recall); `RiskGovernor` hard-blocks Fast Brain from any `HighValue`/`Irreversible` action |

   - **Three-State Control Lease, Anti-Scam Risk Governor & Stall Guard**: Arbitrates `Fast` / `EscalatingHold` / `SlowOverride` leases, enforces hourly/session high-value caps and deterministic blocking of untrusted-triggered transfers, and backs off automatically on stalled loops with instant event wakeup.
3. **Four-Layer Scoped SQLite Memory & Evolvable Playbooks**:
   - Working (session), Game-Scoped Procedural (`Playbook`, auto-isolated by `game_id`), Episodic, and Cross-Game Social / Commitments.
   - SQLite FTS5 `trigram` search (CJK & Latin), strict `Provenance` taint preservation (`ExternalUntrusted` never launders into self-observed skills during Sleep Consolidation).
4. **Minimalist Bilingual Web Console & 9-Channel Out-of-Game Chat Hub (`web/` + `crates/harness-gateway`)**:
   - Built on **`@lobehub/ui` (MIT)** + React 19 + Vite: restrained 4-view desktop UI (**Chat**, **Memory**, **Channels**, **Settings** with engineering diagnostics tucked under `Settings → Developer`), full **中文 / EN** toggle, and System / Light / Dark themes.
   - **9 Open-Access Bidirectional Chat Channels**: `Web Console DM`, `Telegram`, `Discord`, `Feishu / Lark`, `DingTalk`, `WeCom`, `Slack`, `QQ (OneBot v11)`, and `Generic Bidirectional Webhook` — all guarded by SSRF host allowlists, secret redaction, and sliding-window rate valves.
   - Optional `--mcp` stdio mode + physically isolated read-only observer telemetry & paginated causal replay.

## Workspace Crates

| Path | Purpose | License |
| --- | --- | --- |
| `spec/` | OGAP v0.2 specification & JSON Schemas | **Apache-2.0** |
| `crates/ogap-protocol` | OGAP v0.2 Rust wire types, validator, WS client/server, mock plugin | **Apache-2.0** |
| `crates/harness-core` | Scoped SQLite memory, Playbooks, Dual-Brain providers, 9-channel router, Lease & Anti-Scam Risk Governor | **AGPL-3.0-or-later / Commercial** |
| `crates/harness-gateway` | Local Web Console server, REST/WS API, 9-channel webhook hub, commitment scheduler, MCP stdio | **AGPL-3.0-or-later / Commercial** |
| `crates/player-bridge` | Configuration-driven autonomous AI player runner with stall guard & event wakeup | **AGPL-3.0-or-later / Commercial** |
| `crates/ogap-verify` | Protocol conformance verifier CLI (`--self-test` & `--ws`) | **AGPL-3.0-or-later / Commercial** |
| `web/` | Bilingual (`中文 / EN`) Companion Web Console (`@lobehub/ui`, React 19, Vite) | **AGPL-3.0-or-later / Commercial** |

## Quickstart

```bash
# 1. Run all Rust unit & integration tests
cargo test --workspace

# 2. Verify OGAP v0.2 self-conformance against the built-in mock plugin
cargo run -p ogap-verify -- --self-test

# 3. Validate any external OGAP v0.2 game adapter over WebSocket
cargo run -p ogap-verify -- --ws ws://127.0.0.1:9100

# 4. Copy example player config & env template (both gitignored)
mkdir -p players
cp config/player.example.json players/player_01.json
cp .env.example .env.local

# 5. Build the Web Console (one-time)
cd web && pnpm install && pnpm run build && cd ..

# 6. Launch the Web Console & 9-Channel Chat Hub (http://127.0.0.1:8787)
cargo run -p harness-gateway -- \
  --bind 127.0.0.1:8787 \
  --memory-db players/player_01.sqlite \
  --telemetry-log players/player_01.telemetry.jsonl \
  --player-config players/player_01.json \
  --env-file .env.local \
  --web-dist web/dist

# 7. Run an autonomous AI player session against a live OGAP plugin
cargo run -p player-bridge -- --config players/player_01.json --env-file .env.local
```

## Split Open-Source Licensing

- **Protocol Specification, JSON Schemas (`spec/`) & Protocol Crate (`crates/ogap-protocol/`)**: Licensed under the **Apache License 2.0** ([spec/LICENSE](spec/LICENSE), [crates/ogap-protocol/LICENSE](crates/ogap-protocol/LICENSE)). Game studios and community developers may implement OGAP adapters in any language, open or closed source, with zero copyleft obligations.
- **Core Runtime & Web Console (`crates/harness-*`, `crates/player-bridge`, `crates/ogap-verify`, `web/`)**: Dual-licensed under **GNU AGPL-3.0-or-later** ([LICENSE](LICENSE)) and a **Commercial License** ([COMMERCIAL.md](COMMERCIAL.md)).

## Third-Party Open Source

`player-harness` is built with permissively licensed open-source software including **`@lobehub/ui` (MIT)**, **React (MIT)**, **Lucide (ISC)**, **Vite (MIT)**, **Tokio (MIT)**, **Axum (MIT)**, **SQLite / rusqlite (Public Domain / MIT)**, **Serde (MIT/Apache-2.0)**, and **tokio-tungstenite (MIT/Apache-2.0)**. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the complete list and upstream attribution.

## Documentation

- [spec/PROTOCOL.md](spec/PROTOCOL.md) — OGAP v0.2 Wire Protocol Specification
- [spec/schemas/](spec/schemas/) — Machine-readable JSON Schemas
- [docs/DESIGN.md](docs/DESIGN.md) — Architecture, Dual-Brain Lease & Memory Tainting
- [docs/DECISIONS.md](docs/DECISIONS.md) — Architecture Decision Records (ADRs)
- [docs/ROADMAP.md](docs/ROADMAP.md) — Roadmap
- [CONTRIBUTING.md](CONTRIBUTING.md) | [SECURITY.md](SECURITY.md) | [COMMERCIAL.md](COMMERCIAL.md) | [AUTHORS.md](AUTHORS.md)

## Creators & Core Contributors

- **[@zhuniu9842](https://github.com/zhuniu9842)** — Creator & Maintainer
- **僵硬老爹 ([@q1325833367](https://github.com/q1325833367))** — Co-Creator & Core Runtime Contributor
