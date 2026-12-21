# game-harness

English | [简体中文](README.zh-CN.md) | **AI Agents**: [AGENTS.md](AGENTS.md) · [llms.txt](llms.txt) · [Adapter Builder Skill](skills/ogap-adapter-builder/SKILL.md)

Open, game-agnostic runtime harness and wire protocol (**OGAP — Open Game Agent Protocol v0.2**) enabling autonomous AI players to inhabit, remember, socialize, and play inside real multiplayer and single-player games — with **Player Sovereignty de-conditioning** (zero scripted personas, zero assistant servility), **100% configuration-driven brains**, and **verifiable parity**.

## Why game-harness?

Most AI game-agent frameworks either hardcode a single game, treat the agent as a stateless single-session bot, or lack a clean protocol boundary between game rules and player cognition.

`game-harness` separates **the player** from **the game**:
- **The game** owns accounts, rules, visibility bounds, and atomic actions via an external **OGAP v0.2** adapter (written in any language).
- **The harness** owns the AI player's **cross-game identity, four-layer memory, evolvable per-game Playbooks, dual-brain routing, offline chat channels, and scheduled commitments** — even when no game is running.

## Core Architecture

1. **Universal Protocol (`spec/` + `crates/ogap-protocol` — Apache-2.0)**:
   - Real-time gaming extension over JSON-RPC 2.0 (`ogap/handshake`, `ogap/observe`, `ogap/act`, `ogap/cancel`, `ogap/decision_frame`, `ogap/decision_reply`, `ogap/event`, `ogap/action_result`).
   - Structural `{ trusted_meta, untrusted_fields }` taint separation, `trace_id` idempotency, CAS `expected_state_version`, `modal_lock` & `concurrency_group` arbitration, and declarative `parity_declaration`.
   - Machine-readable JSON Schemas ([spec/schemas/](spec/schemas/)) + `ogap-verify` conformance verifier CLI.
2. **Three-Tier Dual-Brain Runtime (`crates/harness-core` + `crates/player-bridge`)**:
   - **Slow Brain (`SlowBrainProvider`)**: Vendor-agnostic CLI runner (with coding/shell tools disabled) or OpenAI-compatible HTTP endpoint for deliberation, social memory, offline chat, and Playbook evolution.
   - **Fast Brain (`DecisionBrainProvider`)**: Keep-alive HTTP decisions client evaluating bounded Playbooks & atomic actions within frame TTL, with explicit `escalate_unknown` handoff.
   - **Three-State Control Lease, Risk Governor & Stall Guard**: Arbitrates `Fast` / `EscalatingHold` / `SlowOverride` leases, caps high-value actions, and backs off automatically on repeated stalled actions with instant event wakeup.
3. **Four-Layer Scoped SQLite Memory & Evolvable Playbooks**:
   - Working (session), Game-Scoped Procedural (`Playbook`, auto-isolated by `game_id`), Episodic, and Cross-Game Social / Commitments.
   - SQLite FTS5 `trigram` search (CJK & Latin), strict `Provenance` taint preservation (`ExternalUntrusted` never launders into self-observed skills during Sleep Consolidation).
4. **Minimalist Bilingual Web Console & 9-Channel Offline Chat Hub (`web/` + `crates/harness-gateway`)**:
   - Built on **`@lobehub/ui` (MIT)** + React 19 + Vite: restrained 4-view desktop UI (**Chat**, **Memory**, **Channels**, **Settings** with engineering diagnostics tucked under `Settings → Developer`), full **中文 / EN** toggle, and System / Light / Dark themes.
   - **9 Open-Access Bidirectional Offline Chat Channels**: `Web Console DM`, `Telegram`, `Discord`, `Feishu / Lark`, `DingTalk`, `WeCom`, `Slack`, `QQ (OneBot v11)`, and `Generic Bidirectional Webhook` — all guarded by SSRF host allowlists, secret redaction, and sliding-window rate valves.
   - Optional `--mcp` stdio mode + physically isolated read-only observer telemetry & paginated causal replay.

## Workspace Crates

| Path | Purpose | License |
| --- | --- | --- |
| `spec/` | OGAP v0.2 specification & JSON Schemas | **Apache-2.0** |
| `crates/ogap-protocol` | OGAP v0.2 Rust wire types, validator, WS client/server, mock plugin | **Apache-2.0** |
| `crates/harness-core` | Scoped SQLite memory, Playbooks, Dual-Brain providers, 9-channel router, Lease & Risk Governor | **AGPL-3.0-or-later / Commercial** |
| `crates/harness-gateway` | Local Web Console server, REST/WS API, 9-channel webhook hub, offline scheduler, MCP stdio | **AGPL-3.0-or-later / Commercial** |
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

# 6. Launch the Web Console & 9-Channel Offline Chat Hub (http://127.0.0.1:8787)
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

`game-harness` is built with permissively licensed open-source software including **`@lobehub/ui` (MIT)**, **React (MIT)**, **Lucide (ISC)**, **Vite (MIT)**, **Tokio (MIT)**, **Axum (MIT)**, **SQLite / rusqlite (Public Domain / MIT)**, **Serde (MIT/Apache-2.0)**, and **tokio-tungstenite (MIT/Apache-2.0)**. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the complete list and upstream attribution.

## Documentation

- [spec/PROTOCOL.md](spec/PROTOCOL.md) — OGAP v0.2 Wire Protocol Specification
- [spec/schemas/](spec/schemas/) — Machine-readable JSON Schemas
- [docs/DESIGN.md](docs/DESIGN.md) — Architecture, Dual-Brain Lease & Memory Tainting
- [docs/DECISIONS.md](docs/DECISIONS.md) — Architecture Decision Records (ADRs)
- [docs/ROADMAP.md](docs/ROADMAP.md) — Roadmap
- [CONTRIBUTING.md](CONTRIBUTING.md) | [SECURITY.md](SECURITY.md) | [COMMERCIAL.md](COMMERCIAL.md)
