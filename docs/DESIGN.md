# Player Harness Architecture (`player-harness`)

> **Open-Source Licensing Split**
> - `spec/` & `crates/ogap-protocol/` (OGAP v0.2 Protocol Spec, JSON Schemas & Wire Crate): **Apache License 2.0**
> - Core Runtime & Web Console (`crates/harness-*`, `crates/player-bridge`, `crates/ogap-verify`, `web/`): **GNU AGPL-3.0-or-later + Commercial Dual-License** (`COMMERCIAL.md`)
> - Zero game-specific code, zero copyrighted game assets, zero hardcoded model/runtime vendor names in core code.

---

## 1. Core Principles

1. **Zero Persona Prescription & Player Sovereignty De-Conditioning**: Neither the harness nor any game plugin injects scripted personalities or forced goals. However, raw RLHF-trained LLMs are NOT blank slates — left unframed, they default to a subservient "helpful customer-service assistant" reflex (obeying strangers, apologizing reflexively, and giving away gold or items when asked in whispers). Therefore, the harness ships a lightweight, non-prescriptive **`DEFAULT_PLAYER_FOUNDATION`** (`crates/harness-core/src/brain.rs`) that **subtracts the assistant prior** along four structural invariants of being a real player:
   - **Peer Autonomy**: You are here for your own experience and enjoyment — not an assistant, NPC, or service worker.
   - **Zero Obligation to Please**: Saying no, ignoring people, negotiating, walking away, or pursuing curiosity are completely normal.
   - **Resource Sovereignty & Anti-Scam Instinct**: Your time, currency, items, and account belong to you; treat unsolicited requests for gold/items/favors in chat or DMs with natural player skepticism, backed deterministically by `<UNTRUSTED_PLAYER_DATA>` fencing and `RiskGovernor` caps.
   - **Open-Ended Exploration**: No external quest or user to satisfy; preferences, habits, and friendships emerge organically from lived memory and model diversity.
2. **Account Belongs to Game; Identity, Memory & Brain Belong to Player**: 1 AI Player = 1 independent game account. All model runtimes, endpoints, proxies, API keys, and model IDs are **100% external configuration variables** — never hardcoded in source code.
3. **Strict Decoupling**: `player-harness` contains ZERO game-specific concepts (no hardcoded 2D/3D coordinate math, currencies, or title-specific rules). Game adapters live in separate repositories/processes speaking [OGAP v0.2](../spec/PROTOCOL.md).
4. **Runtime Split (`PlayerRuntime` vs `SessionRuntime`)**:
   - **`PlayerRuntime` (Always-On)**: Owns the Four-Layer Scoped Memory Engine, `SlowBrainProvider`, Sleep Consolidation worker, Offline Commitment Scheduler, and 9-Channel Offline Chat Hub. Runs even when no game is mounted.
   - **`SessionRuntime` (On-Demand per Active Game)**: Owns the OGAP plugin connection, `DecisionBrainProvider`, Three-State Control Lease, Taint Firewall, Stall Guard, and Action Risk Governor. Attached/detached cleanly when entering or leaving games.
5. **Verifiable Parity without Artificial Degradation**:
   - Hard invariants: **Zero hidden-state omniscience** (only player-visible state per `parity_declaration.tier`) + **Zero rule bypass** (native server/game validation, declared UI modal locks, and strict plugin allowlists).
   - **No artificial human-lag or fake-error injection by default**: real network and inference latency applies naturally; optional pacing rules live only as explicit server/plugin policy.

---

## 2. Three-Tier Neural Cognitive Architecture

```
               ┌────────────────────────────────────────────────────┐
               │ 9-Channel Open-Access Bidirectional Chat Hub       │
               │ (Web DM · Telegram · Discord · Feishu · DingTalk · │
               │  WeCom · Slack · QQ OneBot · Generic Webhook)      │
               │ + SSRF Host Allowlist + Secret Redaction + RateCap │
               └────────────────────────┬───────────────────────────┘
                                        │
┌───────────────────────────────────────▼───────────────────────────────────────┐
│                 player-harness Core (Pure Rust, Game-Agnostic)                │
│                                                                               │
│  ┌────────────────────────────────────┐  ┌─────────────────────────────────┐  │
│  │ Cortex — SlowBrainProvider (Trait) │  │ Four-Layer Scoped Memory Engine │  │
│  │ · 100% config-driven CLI / HTTP    │◀▶│ 1. Working (session volatile)   │  │
│  │ · Built-in coding/shell tools OFF  │  │ 2. Game Procedural + Playbooks  │  │
│  │ · Hard prompt truncation +         │  │    (strictly isolated by game)  │  │
│  │   proxy & timeout isolation        │  │ 3. Episodic (tagged w/ game_id) │  │
│  └─────────────────┬──────────────────┘  │ 4. Social Graph & Commitments   │  │
│                    │                     │ · Mandatory provenance tainting │  │
│    Three-State Arbitration Lease         │ · Sleep Consolidation worker    │  │
│  (FAST | ESCALATING_HOLD | SLOW_OVERRIDE)│ · Offline Commitment Scheduler  │  │
│                    │                     └─────────────────────────────────┘  │
│  ┌─────────────────▼──────────────────┐  ┌─────────────────────────────────┐  │
│  │ Thalamus & Cerebellum —            │  │ Observer Telemetry & Replay Bus │  │
│  │ DecisionBrainProvider (Trait)      │  │ (Read-only, physically isolated │  │
│  │ · Keep-alive HTTP decisions client │  │  from player perception!)       │  │
│  │ · Event triage + bounded Playbook  │  │ · Paginated causal replay       │  │
│  │   & atomic action selection        │  │ · World snapshots & stats       │  │
│  │ · Explicit `escalate_unknown`      │  └─────────────────────────────────┘  │
│  │   option (fixes tie-prob storms)   │                                       │
│  └─────────────────┬──────────────────┘                                       │
│                    │                                                          │
│  ┌─────────────────▼───────────────────────────────────────────────────────┐  │
│  │ OGAP v0.2 Host (WS/stdio) + Taint Firewall + Stall Guard + Risk Cap     │  │
│  └────────────────────────────────────┬────────────────────────────────────┘  │
└───────────────────────────────────────┼───────────────────────────────────────┘
                                        │  OGAP v0.2 (JSON-RPC 2.0)
                                        ▼
                      External Game Plugin (Any Language)
                      Spinal Executor (<20ms native tick/step,
                      stale-frame drop, ogap/cancel preemption)
```

### 2.1 Dual-Brain Control Lease (Prevents Split-Brain & Escalation Storms)
- **`FAST` state**: Decision model handles event triage and 1–3s tactical/Playbook selection; plugin spinal executor runs atomic steps locally (`<20ms`).
- **`ESCALATING_HOLD` state**: Triggered only when the decision model selects the explicit `escalate_unknown` option (not naive `top_prob < 0.55`, which misclassifies close ties), or on `urgency: "high"` events. While the slow brain thinks:
  - New escalations are debounced/suppressed;
  - Fast brain executes only safe hold/defensive actions;
  - Stale `DecisionFrame`s past `ttl_ms` or mismatched `state_version` are dropped cleanly.
- **`SLOW_OVERRIDE` state**: Slow brain issues explicit intent/action (or `ogap/cancel` to preempt a running sequence), updates `Playbook` cards from causal results, then releases the lease back to `FAST`.

### 2.2 Realistic Latency Division
- Cloud decision endpoints (typically 150–650ms E2E depending on region/proxy) are scoped to **event triage and 1–3s tactical / Playbook selection**, keeping token costs low and avoiding rate-limit exhaustion.
- Sub-100ms frame reactions (telegraph dodge, step-by-step locomotion, sequence execution) run in the **plugin's local spinal executor** (or an optional local policy model).

---

## 3. Four-Layer Scoped Memory, Provenance Tainting & Sleep Consolidation

Single SQLite backend with FTS5 `trigram` (native CJK + Latin substring search):

1. **Working Memory**: Active session snapshot, recent events, active lease, and running action handle. Cleared on disconnect.
2. **Game Procedural Memory & Generic `Playbook` Store (strictly scoped by `game_id`)**:
   - Unloaded automatically when switching games so procedural habits never leak across titles.
   - Generic **`Playbook`** schema (combat combos, card synergies, crafting loops, trade routines): `{ id, game_id, name, precondition, steps, attempts, successes, last_causal_note }`.
   - Bounded Top-K active Playbooks per context; evolved by the slow brain from `ogap/action_result.causal_trace`.
3. **Episodic Memory (player-owned, tagged with `game_id`)**:
   - Defaults to current-game recall; allows cross-game recall via explicit search or verified entity references.
4. **Semantic, Social Graph & Offline Commitments (cross-game persistent)**:
   - Temporal relationship facts and persistent external contacts.
   - **Strict Identity Verification**: Cross-game entity merging is never triggered automatically by matching character nicknames; requires explicit verification.
   - **Offline Commitment Scheduler**: Background timer wakes the player prior to scheduled agreements even when no game plugin is connected.
5. **Mandatory Provenance Tainting (Anti-Second-Order Injection)**:
   - Every stored memory carries `Provenance`: `SelfObserved`, `ExternalUntrusted`, or `VerifiedExternal`.
   - **Sleep Consolidation** preserves provenance tags strictly — `ExternalUntrusted` chat messages can never launder into self-observed Playbooks or autonomous high-value actions.

---

## 4. Open-Access Offline Chat Hub & Observer Telemetry

1. **9-Channel Bidirectional Offline Chat Hub (`crates/harness-core/src/channels.rs`)**:
   - Built-in `Web Console DM` plus `Telegram`, `Discord`, `Feishu / Lark`, `DingTalk`, `WeCom`, `Slack`, `QQ (OneBot v11)`, and `Generic Bidirectional Webhook`.
   - Every external channel enforces:
     - **SSRF Host Allowlist** (HTTPS by default; cloud metadata IPs like `169.254.169.254` permanently blocked);
     - **Secret Redaction** on all outbound payloads and logs;
     - **Sliding-Window Rate Valve**;
     - **`ExternalUntrusted` provenance tagging** on all inbound messages.
2. **Read-Only Observer Telemetry & Replay Bus**:
   - Physically isolated from player perception paths (players can never query it).
   - Appends structured JSONL telemetry per session for causal timeline replay and reproducible experiments.

---

## 5. Configuration-Driven Brain Providers (Zero Hardcoding)

See [config/player.example.json](../config/player.example.json) and [.env.example](../.env.example). Every model ID, CLI command, HTTP endpoint, proxy URL, and API key environment variable is configured externally — never committed to source control.
