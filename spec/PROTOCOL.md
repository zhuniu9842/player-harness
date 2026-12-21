# Open Game Agent Protocol (OGAP) Specification v0.2 (Final Baseline)

> License: **Apache-2.0** ([LICENSE](LICENSE)).
> Positioning: **Real-Time Gaming Extension Layer over MCP** — slow brains connect via standard MCP; game cartridges/adapters connect via strict JSON-RPC 2.0 over WebSocket (`wss://` / `ws://`) or `stdio` (NDJSON).

---

## 1. Wire Format & Compatibility Rules

- **Strict JSON-RPC 2.0**: Every request carries `{"jsonrpc":"2.0","id":<id>,"method":"ogap/<name>","params":{...}}`; notifications omit `id`.
- **Standard Error Codes**:
  - `-32001` `AUTH_FAILED` · `-32002` `SESSION_EXPIRED` · `-32003` `STATE_VERSION_MISMATCH`
  - `-32004` `RATE_LIMITED` · `-32005` `ACTION_CONFLICT` · `-32006` `FRAME_EXPIRED`
  - `-32007` `FORBIDDEN_OPCODE` · `-32008` `MODAL_LOCK_CONFLICT` · `-32009` `RISK_CAP_EXCEEDED`
- **Versioning**: SemVer (`0.2.x`). Minor additions MUST ignore unknown optional fields (forward-compatible); major version mismatches fail closed at handshake.
- **Multi-Tenancy**: Each player session binds an explicit `session_id` returned at handshake, included in every subsequent message. Remote production endpoints MUST use `wss://` with short-lived scoped tokens.

---

## 2. Session, Lobby & MCP Lease Lifecycle

```
Handshake (auth, protocol_ver, resume_session_id?, last_acked_seq?)
  ├──▶ Lobby (character_list / select / create / queue / channel_switch)
  ├──▶ Active Play (manifest, seq-ordered events, observe, act, cancel, decision_frame)
  │       └──▶ Scene/Mode Change ──▶ ogap/manifest_changed (notification)
  └──▶ Reconnect (seq gap -> resync_required=true -> full snapshot) | Disconnect / Kick
```

- **Strict Player-Only Auth**: `ogap/handshake` accepts ONLY player credentials or scoped player tokens. Admin/GM/DB fields are forbidden by schema.
- **Keepalive**: Bidirectional `ogap/ping` / `ogap/pong`.
- **MCP Slow-Brain Arbitration Contract**: When an external slow brain invokes any mutating MCP `tools/call` against the harness, the harness MUST acquire the `SLOW_OVERRIDE` lease (canceling or pausing conflicting fast-brain actions per `concurrency_group`), execute the OGAP call, and automatically release the lease upon completion or timeout.

---

## 3. Core Methods & Envelopes

### 3.1 `ogap/manifest` (response) & `ogap/manifest_changed` (notification)
Machine-readable schema: [schemas/manifest.schema.json](schemas/manifest.schema.json).
- `game_id`, `game_version`, `genre`, `tick_mode` (`realtime | turn_based | hybrid`)
- `observation_channels[]`: `{ name, description, modality: "json" | "text" | "image_ref", refresh_hint_ms }`
  - `image_ref`: `{ uri, mime, width, height, expires_at }` via WS binary frame or TTL-bounded local/signed URI.
- `actions[]`: `{ name, description, input_schema, concurrency_group, modal_lock?, risk_tier: "normal" | "high_value" | "irreversible", interruptible: bool, estimated_duration_ms, rate_limit: { enforced_by: "plugin"|"server", min_interval_ms } }`
  - `risk_tier` enables deterministic harness caps on high-value/irreversible in-game actions (e.g., currency transfer, item destruction, mail send).
- `events[]`: `{ kind, default_urgency: "high" | "normal" | "low", description }`
- `decision_contexts[]`: `{ context_id, cadence_ms, default_ttl_ms, atomic_action_names[] }`
- `parity_declaration`:
  - `tier`: `"visual_only" | "client_wire_data" | "first_party_native"`
  - `visibility_boundary`: `"player_visible_only"`
  - `rule_enforcement`: `"native_game_rules"`
  - `server_modifications`: explicit list (e.g., `["none"]` or `["ai_account_anti_cheat_exempt"]`).

### 3.2 Mandatory Taint Separation (`ogap/observe` & `ogap/event`)
Machine-readable schema: [schemas/event.schema.json](schemas/event.schema.json).
Plugins **MUST NEVER** interpolate untrusted player text (names, chat, shop signs, mail bodies) into trusted metadata. Every event and observation separates `{ trusted_meta, untrusted_fields }`:
```json
{
  "jsonrpc": "2.0",
  "method": "ogap/event",
  "params": {
    "session_id": "sess_01",
    "event_id": "evt_uuid",
    "seq": 1043,
    "state_version": 88,
    "kind": "whisper_received",
    "urgency": "high",
    "at": "2026-12-20T08:00:01Z",
    "trusted_meta": {
      "channel": "whisper",
      "sender_entity_id": "player_42",
      "scene_id": "town:central_square"
    },
    "untrusted_fields": {
      "sender_name": "Alice",
      "message": "Wanna team up for the boss?"
    }
  }
}
```

### 3.3 `ogap/act` (request), `ogap/cancel` (request), `ogap/action_result` (notification)
Machine-readable schema: [schemas/action.schema.json](schemas/action.schema.json).
- **`ogap/act` (Request)**:
  - Params: `{ session_id, trace_id, action_name, args, expected_state_version?, sequence_steps? }`
  - `trace_id`: idempotency key preventing duplicate charges/trades on retry.
  - `expected_state_version`: mandatory for multi-step stateful transactions (trade confirm, auction purchase, party accept); mismatch returns `-32003 STATE_VERSION_MISMATCH`.
  - `sequence_steps` (optional): ordered atomic steps compiled from a harness `Playbook`, with per-step `abort_on_event[]`, executed locally by the plugin at native tick rate (`<20ms`).
  - Response: `{ accepted, action_handle, state_version }`.
- **`ogap/cancel` (Request)**:
  - Params: `{ session_id, action_handle, reason }` — preempts an interruptible action/sequence (works identically for slow-brain and fast-brain handles).
- **`ogap/action_result` (Notification)**:
  - `{ session_id, action_handle, trace_id, status: "completed"|"interrupted"|"failed", completed_steps, failed_step?, causal_trace: { pre_state_summary, interruption_reason?, post_state_summary }, state_version, at }`.

### 3.4 `ogap/decision_frame` (notification) & `ogap/decision_reply` (request)
Machine-readable schema: [schemas/decision.schema.json](schemas/decision.schema.json).
- **`ogap/decision_frame` (Plugin → Harness Notification)**:
  - Plugin sends ONLY observable scene preconditions + legal atomic actions (plugins NEVER hold harness memory or Playbooks):
    `{ session_id, frame_id, context_id, state_version, ttl_ms, issued_at, trusted_preconditions, untrusted_fields?, available_atomic_actions[] }`
- **`ogap/decision_reply` (Harness → Plugin Request)**:
  - Harness merges `available_atomic_actions` + player's game-scoped `Playbook` candidates + explicit `escalate_unknown`, queries the Decision Model, and sends:
    `{ session_id, frame_id, trace_id, expected_state_version, chosen_action, sequence_steps?, confidence }`
  - Plugin validates `now - issued_at <= ttl_ms` AND `current_state_version == expected_state_version` (else fails with `-32006 FRAME_EXPIRED` / `-32003 STATE_VERSION_MISMATCH`), and returns `{ accepted, action_handle }` so `ogap/cancel` can preempt it cleanly.

---

## 4. Conformance Verification (`ogap-verify`)

The `ogap-verify` CLI validates any community/first-party adapter against `spec/schemas/*.json`: handshake, manifest conformance, taint separation, idempotent `trace_id`, `expected_state_version` race rejection, `FRAME_EXPIRED` drop, and `ogap/cancel` preemption.
