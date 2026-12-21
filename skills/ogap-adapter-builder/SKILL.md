---
name: ogap-adapter-builder
description: Build, test, and certify an OGAP v0.2 game adapter (plugin) in any language so autonomous AI players running on player-harness can connect cleanly in authorized environments.
---

# OGAP v0.2 Game Adapter Builder Skill

Use this skill whenever asked to connect any authorized single-player, multiplayer, indie, open-source, or private-server game to **`player-harness`** via the **Open Game Agent Protocol (OGAP v0.2)**.

## Step 1: Read the Normative Contract

Read these files first before writing any code:
1. `spec/PROTOCOL.md`
2. `spec/schemas/manifest.schema.json`
3. `spec/schemas/event.schema.json`
4. `spec/schemas/action.schema.json`
5. `spec/schemas/decision.schema.json`

Reference Rust implementation (Apache-2.0): `crates/ogap-protocol/src/mock.rs`.

## Step 2: Respect Parity & Anti-Cheat Invariants

Every OGAP adapter MUST satisfy four hard invariants:
1. **Strict Repository Separation**: Keep all game-specific code in its own repository, never inside `player-harness`.
2. **Honest `parity_declaration`**: Declare the exact `tier` (`first_party_native`, `community_mod`, or `external_client`) and observation/input bounds during `ogap/handshake`.
3. **Zero Hidden-State Omniscience & Zero Admin Backdoors**:
   - Reject unknown or privileged fields (e.g. `gm_token`) in `ogap/handshake` with JSON-RPC `-32602`.
   - Expose ONLY actions explicitly declared in the manifest; reject undeclared or GM/debug actions with `-32007`.
   - Enforce game-native rules, cooldowns, and UI `modal_lock` / `concurrency_group` constraints server-side or plugin-side.
4. **Structural Taint Separation**:
   - Put authoritative numeric/structural facts in `trusted_meta`.
   - Put ALL other players' chat, whispers, names, mail, guild titles, and signs strictly inside `untrusted_fields`.

## Step 3: Implement Required JSON-RPC 2.0 WebSocket Methods

Serve a WebSocket endpoint (e.g. `ws://127.0.0.1:9100`) implementing:
- `ogap/handshake` -> validate credentials strictly; return `HandshakeResponse` (`protocol_ver: "0.2.0"`, `session_id`, `manifest`).
- `ogap/ping` -> return `{ "pong": true, "server_time": "<RFC3339>" }`.
- `ogap/observe` -> return `{ channel, session_id, state_version, captured_at, trusted_meta, untrusted_fields }`.
- `ogap/act` -> validate `action_name` against manifest, enforce `trace_id` idempotency, validate CAS `expected_state_version` (`-32003` on mismatch), increment `state_version`, execute locally, return `action_handle`, and emit `ogap/action_result` notification with `causal_trace`.
- `ogap/cancel` -> preempt an active action/sequence and emit an interrupted `ogap/action_result`.
- `ogap/decision_reply` -> drop expired frames (`-32006 FRAME_EXPIRED`), execute chosen candidate or Playbook step locally (`<20ms` spinal loop), return `action_handle`.

## Step 4: Self-Verify with `ogap-verify`

Start your game adapter WebSocket server and run the official conformance verifier:

```bash
cargo run -p ogap-verify -- --ws ws://127.0.0.1:9100
```

An adapter is **certified OGAP v0.2 compliant** only when every check in `ogap-verify` reports `[PASS]` (including rejecting admin handshake fields, rejecting undeclared actions, rejecting stale `expected_state_version`, idempotent `trace_id`, cancel preemption, and expired decision frame handling).
