# Architecture Decision Records (ADRs)

## ADR-001: Split Open-Source Licensing & Game-Agnostic Repository Boundary
- **Decision**:
  - `player-harness` contains **zero** game-specific code, zero copyrighted game assets, and zero hardcoded model/vendor credentials.
  - **Protocol & Schemas (`spec/` + `crates/ogap-protocol/`)**: Licensed under **Apache License 2.0** so game studios, indie developers, and community contributors can implement OGAP v0.2 adapters in any language, open or closed source, with zero copyleft friction.
  - **Core Runtime & Web Console (`crates/harness-*`, `crates/player-bridge`, `crates/ogap-verify`, `web/`)**: Dual-licensed under **GNU AGPL-3.0-or-later** + **Commercial License** (`COMMERCIAL.md`). Free for individuals, researchers, and open-source deployments; proprietary/closed-source commercial services can obtain a commercial license.
  - All game-specific adapters live in separate repositories and separate OS processes communicating exclusively over OGAP v0.2.

## ADR-002: OGAP v0.2 as a Real-Time Gaming Extension over JSON-RPC 2.0 / MCP
- **Decision**:
  - External agent runtimes can connect to the harness over standard **MCP** (`--mcp` stdio mode); game adapters connect over **OGAP v0.2** (JSON-RPC 2.0 over WebSocket/stdio).
  - OGAP v0.2 adds real-time gaming primitives missing from generic tool-call protocols: `DecisionFrame` (`frame_id`, `state_version`, `ttl_ms`), `ogap/cancel` preemption, idempotent `trace_id`, CAS `expected_state_version` transaction locks, UI `modal_lock` & `concurrency_group` arbitration, and mandatory `{ trusted_meta, untrusted_fields }` taint separation.
  - Instead of maintaining heavy per-language SDKs by hand, `player-harness` ships **machine-readable JSON Schemas (`spec/schemas/`) + `ogap-verify` conformance test CLI** so developers (and coding agents) can build and validate adapters in any language in minutes.

## ADR-003: Verifiable Parity via Declarative `parity_declaration`
- **Decision**:
  - Different games expose different integration depths (native studio API, dedicated-server plugin, or external observation/input bridge).
  - Rather than pretending all adapters share identical mechanics, every OGAP plugin MUST declare an explicit `parity_declaration.tier` (`first_party_native`, `community_mod`, `external_client`) plus declared observation/input bounds during `ogap/handshake`.
  - The harness enforces zero hidden-state omniscience by contract and never injects artificial human-lag or fake errors by default; any pacing/rate constraints are explicitly owned by the game server or plugin policy.

## ADR-004: Three-Tier Neural Brain Architecture (100% Configuration-Driven)
- **Decision**:
  - Separate cognition into three explicit tiers:
    1. **Cortex (`SlowBrainProvider`)**: Deliberation, long-term memory, social conversation, offline chat, and Playbook evolution (via any CLI runner or OpenAI-compatible HTTP endpoint).
    2. **Thalamus & Cerebellum (`DecisionBrainProvider`)**: Low-latency keep-alive HTTP decisions endpoint for event triage and bounded candidate/Playbook selection within frame TTL.
    3. **Spinal Executor (Game Plugin)**: Sub-20ms deterministic step execution, stale-frame dropping, and `ogap/cancel` preemption inside the game adapter.
  - Use an explicit `escalate_unknown` choice + **Three-State Control Lease** (`FAST | ESCALATING_HOLD | SLOW_OVERRIDE`) to eliminate split-brain conflicts and tie-probability escalation storms.
  - **Zero hardcoded vendors or model IDs**: Every provider, binary, endpoint, model name, proxy, and key env var is supplied externally at runtime.

## ADR-005: Four-Layer Scoped Memory, Provenance Tainting & Open Channel Hub
- **Decision**:
  - Single-file SQLite + FTS5 (`trigram` for CJK + Latin) stores Working, Game-Scoped Procedural (`Playbook`), Episodic, and Cross-Game Social/Commitment layers.
  - Every stored record preserves strict `Provenance` (`SelfObserved` / `ExternalUntrusted` / `VerifiedExternal`); Sleep Consolidation never launders untrusted hearsay into self-observed Playbooks or autonomous actions.
  - Always-on **Offline Chat & Commitment Hub** runs even when no game is mounted, supporting 9 open-access bidirectional channels (`Web DM`, `Telegram`, `Discord`, `Feishu/Lark`, `DingTalk`, `WeCom`, `Slack`, `QQ OneBot v11`, `Generic Webhook`) behind SSRF host allowlists, secret redaction, and sliding-window rate valves.
  - **Observer Telemetry & Replay Bus** is physically isolated and strictly read-only so players can never inspect privileged observer streams.
