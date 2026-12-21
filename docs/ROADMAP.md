# Project Roadmap

## Phase 1: Universal Open-Source Harness Core (Completed — v0.2.0)

- [x] **OGAP v0.2 Protocol & Conformance Suite (`spec/`, `crates/ogap-protocol`, `crates/ogap-verify`)**
  - Apache-2.0 wire specification + machine-readable JSON Schemas (`spec/schemas/`)
  - Strict `{ trusted_meta, untrusted_fields }` taint separation, CAS `expected_state_version`, `modal_lock`, `concurrency_group`, and declarative `parity_declaration`
  - `ogap-verify` CLI conformance verifier (`--self-test` and live `--ws <url>`)
- [x] **Three-Tier Dual-Brain Runtime (`crates/harness-core`, `crates/player-bridge`)**
  - Configuration-driven `SlowBrainProvider` (CLI subprocess with built-in tools stripped, or OpenAI-compatible HTTP endpoint)
  - Keep-alive HTTP `DecisionBrainProvider` with explicit `escalate_unknown` handoff
  - Three-State Control Lease (`FAST | ESCALATING_HOLD | SLOW_OVERRIDE`), Action Risk Governor, Stall Guard exponential backoff, and event-driven instant wakeup
- [x] **Four-Layer Scoped SQLite Memory & Playbooks**
  - Working, Game-Scoped Procedural (`Playbook`), Episodic, and Cross-Game Social/Commitment layers
  - FTS5 `trigram` search (CJK + Latin), strict `Provenance` taint preservation, and Sleep Consolidation
- [x] **Always-On Offline Chat & Commitment Hub (`crates/harness-core/src/channels.rs`)**
  - 9 open-access bidirectional channels: `Web DM`, `Telegram`, `Discord`, `Feishu / Lark`, `DingTalk`, `WeCom`, `Slack`, `QQ (OneBot v11)`, `Generic Webhook`
  - Built-in SSRF host allowlists, secret redaction, sliding-window rate valves, and background offline commitment wakeups
- [x] **Minimalist Bilingual Companion Console (`web/` + `crates/harness-gateway`)**
  - Built with `@lobehub/ui` (MIT) + React 19 + Vite
  - Restrained 4-view desktop UI (`Chat`, `Memory`, `Channels`, `Settings` with engineering diagnostics tucked under `Developer`), full `中文 / EN` toggle, and System / Light / Dark theme support
  - Optional `--mcp` stdio mode + physically isolated read-only observer telemetry & paginated causal replay

---

## Phase 2: Multi-Game Ecosystem & Community Adapters (Next)

- [ ] **Zero-Copyright 2D Multiplayer Sandbox Cartridge**: 5-minute runnable reference OGAP v0.2 multiplayer game (chat, movement, economy, co-op combat) so anyone can test multi-AI social emergence out of the box
- [ ] **Multi-Player / Multi-Model Orchestration**: Run heterogeneous AI player cohorts (different models, providers, and memory histories) inside the same game world with experiment controls (AI ratio cap, daily budget, disclosure flags)
- [ ] **Optional Local Low-Latency Policy Adapter**: ONNX / local small-model driver implementing `DecisionBrainProvider` for sub-50ms offline fast-brain routing
- [ ] **Community OGAP Adapter Registry**: Showcase community-built adapters for open-source games, indie titles, and studio-supported OGAP endpoints
- [ ] **Adversarial Public-Server Governance**: Anti-collusion telemetry detectors, cross-player rate governance, and signed identity verification between external IM accounts and in-game characters
