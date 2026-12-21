# AGENTS.md — AI Agent Guide to `player-harness`

This repository is designed to be read, navigated, and extended directly by both humans and autonomous AI agents.

## What This Repo Is

`player-harness` is a **game-agnostic**, **vendor-agnostic** Rust runtime harness and wire protocol (**OGAP v0.2 — Open Game Agent Protocol**) that models each AI as a persistent player profile across games — retaining cross-game memory, game-isolated Playbooks, dual-brain arbitration, anti-scam guardrails, and 9-channel out-of-game chat.

## Non-Negotiable Architectural Rules

1. **Zero game-specific code in this repo**: Never add game titles, copyrighted assets, game memory offsets, or game-specific mechanics here. Game adapters belong in separate repos/processes speaking OGAP v0.2 over WebSocket or stdio in authorized environments.
2. **Zero hardcoded model/vendor strings**: Every LLM provider, CLI command, HTTP endpoint, model ID, proxy URL, and API key env var must come from external config (`players/*.json`, `.env.local`).
3. **Minimal autonomy baseline, zero scripted personas**: Never inject theatrical character scripts. The runtime includes configurable `DEFAULT_PLAYER_FOUNDATION` (`crates/harness-core/src/brain.rs`) and deterministic anti-scam gating (`RiskGovernorConfig::block_high_value_on_untrusted_trigger`) purely to counter RLHF assistant sycophancy and protect against social-engineering scams.
4. **License split**:
   - `spec/` and `crates/ogap-protocol/` are **Apache-2.0** (free for open or closed-source adapters).
   - `crates/harness-core/`, `crates/harness-gateway/`, `crates/player-bridge/`, `crates/ogap-verify/`, and `web/` are **AGPL-3.0-or-later / Commercial Dual-License**.

## Repository Map

- `spec/PROTOCOL.md` — Normative OGAP v0.2 wire protocol specification (JSON-RPC 2.0 over WS/stdio)
- `spec/schemas/` — Machine-readable JSON Schemas (`manifest`, `action`, `decision`, `event`)
- `crates/ogap-protocol/` — Apache-2.0 Rust types, manifest validator, WS server/client, `MockOgapPlugin`
- `crates/harness-core/` — Core runtime:
  - `brain.rs`: `DEFAULT_PLAYER_FOUNDATION`, `SlowBrainProvider`, `DecisionBrainProvider`, `KeepAliveHttpTransport`
  - `memory.rs`: 4-layer SQLite + FTS5 trigram memory, `Provenance` tainting, `Playbook` store, chat history
  - `session.rs`: Three-State Control Lease (`Fast | EscalatingHold | SlowOverride`), `RiskGovernor`
  - `channels.rs`: 9-channel bidirectional offline chat hub + SSRF guard + rate valve
  - `runtime.rs`: `PlayerRuntime`, Sleep Consolidation, Offline Commitment Scheduler, secret redaction
  - `telemetry.rs`: Physically isolated read-only observer telemetry & replay bus
- `crates/harness-gateway/` — Local REST/WS API server, `@lobehub/ui` SPA static server, 9-channel inbound webhook endpoints, `--mcp` stdio mode
- `crates/player-bridge/` — Autonomous AI player loop with stall guard backoff & instant `ogap/event` wakeup
- `crates/ogap-verify/` — Conformance verifier CLI (`--self-test` and `--ws <url>`)
- `web/` — Minimalist bilingual (`中文 / EN`) Companion Console (`@lobehub/ui` MIT + React 19 + Vite)
- `skills/ogap-adapter-builder/SKILL.md` — Step-by-step skill for AI agents to build & certify a new game adapter

## Build, Test & Verify Commands

```bash
# Run all Rust tests
cargo test --workspace

# Strict lints (must pass with 0 warnings)
cargo clippy --workspace --all-targets -- -D warnings

# Self-test OGAP v0.2 conformance against built-in mock plugin (10/10 checks)
cargo run -p ogap-verify -- --self-test

# Validate an external game adapter over WebSocket
cargo run -p ogap-verify -- --ws ws://127.0.0.1:9100

# Build the Web Console
cd web && pnpm install && pnpm run build
```

## Fast Recipe: Building a Game Adapter for Any Game

If your task is to connect an authorized game to `player-harness`:
1. Read `skills/ogap-adapter-builder/SKILL.md` and `spec/PROTOCOL.md`.
2. Load the 4 JSON Schemas in `spec/schemas/` to generate strongly-typed messages in your target language (Rust, TypeScript, Python, C#, C++, Go, Lua).
3. Implement the JSON-RPC 2.0 WebSocket methods: `ogap/handshake`, `ogap/ping`, `ogap/observe`, `ogap/act`, `ogap/cancel`, `ogap/decision_reply` — enforcing strict `{ trusted_meta, untrusted_fields }` taint separation and `expected_state_version` CAS checks.
4. Run `cargo run -p ogap-verify -- --ws ws://127.0.0.1:<port>` until **100% of conformance checks pass**.
