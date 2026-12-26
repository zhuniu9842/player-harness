//! On-demand `SessionRuntime`: OGAP v0.2 Host with Three-State Dual-Brain Control Lease,
//! Deterministic Action Risk Governor, Stale-Frame Drop, and Playbook Causal Feedback Loop.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use ogap_protocol::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::brain::{
    CandidateKind, DecisionBrainProvider, DecisionCandidate, DecisionQuery,
    ESCALATE_UNKNOWN_CANDIDATE, SlowBrainRequest, UntrustedSnippet,
};
use crate::error::{HarnessError, Result};
use crate::runtime::PlayerRuntime;
use crate::telemetry::TelemetryKind;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlLeaseState {
    Fast,
    EscalatingHold {
        since: DateTime<Utc>,
        reason: String,
    },
    SlowOverride {
        owner_trace_id: String,
        concurrency_group: String,
        expires_at: DateTime<Utc>,
    },
}

fn default_true() -> bool {
    true
}

/// Operator-whitelisted game cartridge definition for autonomous login (`mount`), logout (`unmount`),
/// and game switching (`switch`). The AI player may NEVER connect to an unlisted endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CartridgeEntry {
    pub game_id: String,
    #[serde(default)]
    pub display_name: String,
    /// WebSocket URL for an external OGAP v0.2 plugin, or `"mock"` for the built-in sandbox mock plugin.
    pub plugin_ws: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// Strict operator-owned allowlist of playable game cartridges.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CartridgeCatalog {
    #[serde(default)]
    pub entries: Vec<CartridgeEntry>,
}

impl CartridgeCatalog {
    pub fn new(entries: Vec<CartridgeEntry>) -> Self {
        Self { entries }
    }

    pub fn find_enabled(&self, game_id: &str) -> Option<&CartridgeEntry> {
        self.entries
            .iter()
            .find(|e| e.enabled && e.game_id == game_id)
    }

    pub fn summary_for_brain(&self) -> Vec<Value> {
        self.entries
            .iter()
            .filter(|e| e.enabled)
            .map(|e| {
                json!({
                    "game_id": e.game_id,
                    "display_name": if e.display_name.is_empty() { &e.game_id } else { &e.display_name },
                    "description": e.description,
                })
            })
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskGovernorConfig {
    pub max_high_value_per_hour: usize,
    pub max_irreversible_per_session: usize,
    pub min_fast_confidence: f64,
    pub max_playbooks_per_frame: usize,
    pub slow_override_ttl_ms: i64,
    /// Deterministic anti-scam guardrail: blocks `HighValue` / `Irreversible` actions
    /// when proposed directly in response to untrusted peer input (e.g. gold-begging whispers).
    #[serde(default = "default_true")]
    pub block_high_value_on_untrusted_trigger: bool,
}

impl Default for RiskGovernorConfig {
    fn default() -> Self {
        Self {
            max_high_value_per_hour: 5,
            max_irreversible_per_session: 2,
            min_fast_confidence: 0.55,
            max_playbooks_per_frame: 6,
            slow_override_ttl_ms: 8000,
            block_high_value_on_untrusted_trigger: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionHandlingOutcome {
    DeferredBySlowOverride,
    DroppedStaleLocal,
    EscalatedToSlowBrain { reason: String },
    Dispatched {
        action_handle: String,
        playbook_id: Option<i64>,
    },
}

struct SessionState {
    lease: ControlLeaseState,
    active_fast_handles: HashMap<String, String>, // concurrency_group -> action_handle
    handle_to_playbook: HashMap<String, i64>,
    high_value_timestamps: VecDeque<DateTime<Utc>>,
    irreversible_count: usize,
    active_stance: Option<String>,
}

/// Active per-game session attached to an always-on `PlayerRuntime`.
pub struct SessionRuntime {
    pub player: Arc<PlayerRuntime>,
    pub plugin: Arc<dyn OgapPlugin>,
    pub decision_brain: Arc<dyn DecisionBrainProvider>,
    pub session_id: String,
    pub manifest: GameManifest,
    pub risk_cfg: RiskGovernorConfig,
    state: Mutex<SessionState>,
}

impl SessionRuntime {
    pub async fn connect(
        player: Arc<PlayerRuntime>,
        plugin: Arc<dyn OgapPlugin>,
        decision_brain: Arc<dyn DecisionBrainProvider>,
        auth: PlayerAuth,
        risk_cfg: RiskGovernorConfig,
    ) -> Result<Arc<Self>> {
        let hs = plugin
            .handshake(HandshakeParams {
                protocol_ver: OGAP_PROTOCOL_VERSION.into(),
                auth,
                resume_session_id: None,
                last_acked_seq: None,
            })
            .await
            .map_err(|e| HarnessError::Adapter(format!("handshake error {}: {}", e.code, e.message)))?;

        hs.manifest
            .validate()
            .map_err(|e| HarnessError::ParityViolation(format!("invalid game manifest: {e}")))?;

        player.telemetry.emit(
            &player.player_id,
            Some(&hs.session_id),
            TelemetryKind::Handshake,
            json!({
                "game_id": hs.manifest.game_id,
                "protocol_ver": hs.protocol_ver,
                "parity_tier": hs.manifest.parity_declaration.tier,
            }),
        );

        Ok(Arc::new(Self {
            player,
            plugin,
            decision_brain,
            session_id: hs.session_id,
            manifest: hs.manifest,
            risk_cfg,
            state: Mutex::new(SessionState {
                lease: ControlLeaseState::Fast,
                active_fast_handles: HashMap::new(),
                handle_to_playbook: HashMap::new(),
                high_value_timestamps: VecDeque::new(),
                irreversible_count: 0,
                active_stance: None,
            }),
        }))
    }

    pub async fn lease_state(&self) -> ControlLeaseState {
        self.state.lock().await.lease.clone()
    }

    /// Sets a bounded 1-line tactical stance (<=120 chars) from the Slow Brain for the Fast Brain.
    pub async fn set_active_stance(&self, stance: Option<String>) {
        let bounded = stance
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(120).collect());
        self.state.lock().await.active_stance = bounded;
    }

    pub async fn active_stance(&self) -> Option<String> {
        self.state.lock().await.active_stance.clone()
    }

    /// Gracefully logs out / unmounts the active game cartridge: cancels any in-flight fast-brain
    /// handles, records observer telemetry, and runs Sleep Consolidation for the ending session.
    pub async fn graceful_disconnect(&self, reason: &str) -> Result<usize> {
        let handles_to_cancel: Vec<String> = {
            let mut st = self.state.lock().await;
            st.active_stance = None;
            st.active_fast_handles.drain().map(|(_, h)| h).collect()
        };
        for h in handles_to_cancel {
            let _ = self
                .plugin
                .cancel(CancelParams {
                    session_id: self.session_id.clone(),
                    action_handle: h,
                    reason: format!("unmount:{reason}"),
                })
                .await;
        }
        self.player.telemetry.emit(
            &self.player.player_id,
            Some(&self.session_id),
            TelemetryKind::Event,
            json!({
                "kind": "session_unmounted",
                "game_id": self.manifest.game_id,
                "reason": reason,
            }),
        );
        self.player.run_sleep_consolidation(20).map(|v| v.len())
    }

    fn set_lease_locked(&self, st: &mut SessionState, next: ControlLeaseState, reason: &str) {
        let prev = st.lease.clone();
        st.lease = next.clone();
        self.player.telemetry.emit(
            &self.player.player_id,
            Some(&self.session_id),
            TelemetryKind::LeaseTransition,
            json!({ "from": prev, "to": next, "reason": reason }),
        );
    }

    fn enforce_risk_locked(
        &self,
        st: &mut SessionState,
        spec: &ActionSpec,
        is_fast_path: bool,
        triggered_by_untrusted: bool,
    ) -> Result<()> {
        if is_fast_path && spec.risk_tier != RiskTier::Normal {
            self.player.telemetry.emit(
                &self.player.player_id,
                Some(&self.session_id),
                TelemetryKind::ParityAudit,
                json!({
                    "blocked_action": spec.name,
                    "risk_tier": spec.risk_tier,
                    "reason": "fast_brain_cannot_execute_high_risk_action"
                }),
            );
            return Err(HarnessError::ParityViolation(format!(
                "fast brain forbidden from executing {:?} action `{}`",
                spec.risk_tier, spec.name
            )));
        }

        if self.risk_cfg.block_high_value_on_untrusted_trigger
            && triggered_by_untrusted
            && spec.risk_tier != RiskTier::Normal
        {
            self.player.telemetry.emit(
                &self.player.player_id,
                Some(&self.session_id),
                TelemetryKind::ParityAudit,
                json!({
                    "blocked_action": spec.name,
                    "risk_tier": spec.risk_tier,
                    "code": ERR_RISK_CAP_EXCEEDED,
                    "reason": "anti_scam_untrusted_high_value_blocked"
                }),
            );
            return Err(HarnessError::ParityViolation(format!(
                "anti-scam guard ({}): blocked {:?} action `{}` triggered by untrusted peer input",
                ERR_RISK_CAP_EXCEEDED, spec.risk_tier, spec.name
            )));
        }

        let now = Utc::now();
        match spec.risk_tier {
            RiskTier::Normal => Ok(()),
            RiskTier::HighValue => {
                let cutoff = now - Duration::hours(1);
                while let Some(front) = st.high_value_timestamps.front() {
                    if *front < cutoff {
                        st.high_value_timestamps.pop_front();
                    } else {
                        break;
                    }
                }
                if st.high_value_timestamps.len() >= self.risk_cfg.max_high_value_per_hour {
                    self.player.telemetry.emit(
                        &self.player.player_id,
                        Some(&self.session_id),
                        TelemetryKind::ParityAudit,
                        json!({
                            "blocked_action": spec.name,
                            "code": ERR_RISK_CAP_EXCEEDED,
                            "reason": "max_high_value_per_hour exceeded"
                        }),
                    );
                    return Err(HarnessError::ParityViolation(format!(
                        "risk cap exceeded ({}): high_value action `{}` blocked",
                        ERR_RISK_CAP_EXCEEDED, spec.name
                    )));
                }
                st.high_value_timestamps.push_back(now);
                Ok(())
            }
            RiskTier::Irreversible => {
                if st.irreversible_count >= self.risk_cfg.max_irreversible_per_session {
                    self.player.telemetry.emit(
                        &self.player.player_id,
                        Some(&self.session_id),
                        TelemetryKind::ParityAudit,
                        json!({
                            "blocked_action": spec.name,
                            "code": ERR_RISK_CAP_EXCEEDED,
                            "reason": "max_irreversible_per_session exceeded"
                        }),
                    );
                    return Err(HarnessError::ParityViolation(format!(
                        "risk cap exceeded ({}): irreversible action `{}` blocked",
                        ERR_RISK_CAP_EXCEEDED, spec.name
                    )));
                }
                st.irreversible_count += 1;
                Ok(())
            }
        }
    }

    /// Slow-Brain / MCP mutating action entry point:
    /// Acquires `SLOW_OVERRIDE`, preempts conflicting fast-brain action handles via `ogap/cancel`,
    /// executes `ogap/act`, and automatically releases the lease back to `FAST`.
    pub async fn execute_slow_action(
        &self,
        trace_id: String,
        action_name: String,
        args: Map<String, Value>,
        expected_state_version: Option<u64>,
    ) -> Result<ActResult> {
        self.execute_slow_action_with_context(
            trace_id,
            action_name,
            args,
            expected_state_version,
            false,
        )
        .await
    }

    /// Context-aware Slow-Brain action entry point supporting deterministic anti-scam gating
    /// when an action was proposed directly in response to untrusted peer input.
    pub async fn execute_slow_action_with_context(
        &self,
        trace_id: String,
        action_name: String,
        args: Map<String, Value>,
        expected_state_version: Option<u64>,
        triggered_by_untrusted: bool,
    ) -> Result<ActResult> {
        let spec = self.manifest.action_spec(&action_name).ok_or_else(|| {
            HarnessError::ParityViolation(format!("action `{action_name}` not declared in manifest"))
        })?;

        let handle_to_cancel = {
            let mut st = self.state.lock().await;
            self.enforce_risk_locked(&mut st, spec, false, triggered_by_untrusted)?;
            self.set_lease_locked(
                &mut st,
                ControlLeaseState::SlowOverride {
                    owner_trace_id: trace_id.clone(),
                    concurrency_group: spec.concurrency_group.clone(),
                    expires_at: Utc::now() + Duration::milliseconds(self.risk_cfg.slow_override_ttl_ms),
                },
                "slow_brain_mutating_call",
            );
            st.active_fast_handles.remove(&spec.concurrency_group)
        };

        if let Some(conflict_handle) = handle_to_cancel {
            self.player.telemetry.emit(
                &self.player.player_id,
                Some(&self.session_id),
                TelemetryKind::CancelIssued,
                json!({ "action_handle": conflict_handle, "reason": "slow_override_preemption" }),
            );
            let _ = self
                .plugin
                .cancel(CancelParams {
                    session_id: self.session_id.clone(),
                    action_handle: conflict_handle,
                    reason: "slow_override_preemption".into(),
                })
                .await;
        }

        self.player.telemetry.emit(
            &self.player.player_id,
            Some(&self.session_id),
            TelemetryKind::ActIssued,
            json!({
                "trace_id": trace_id,
                "action_name": action_name,
                "args": args,
                "source": "slow_brain",
            }),
        );

        let rpc_res = self
            .plugin
            .act(ActParams {
                session_id: self.session_id.clone(),
                trace_id: trace_id.clone(),
                action_name: action_name.clone(),
                args: args.clone(),
                expected_state_version,
                sequence_steps: None,
            })
            .await;

        // Auto-release lease back to Fast
        {
            let mut st = self.state.lock().await;
            self.set_lease_locked(&mut st, ControlLeaseState::Fast, "slow_override_completed");
        }

        let act_res = match rpc_res {
            Ok(res) => res,
            Err(e) => {
                self.player.telemetry.emit(
                    &self.player.player_id,
                    Some(&self.session_id),
                    TelemetryKind::ActRejected,
                    json!({
                        "trace_id": trace_id,
                        "action_name": action_name,
                        "args": args,
                        "code": e.code,
                        "message": e.message,
                        "source": "slow_brain",
                    }),
                );
                return Err(HarnessError::Adapter(format!(
                    "act error {}: {}",
                    e.code, e.message
                )));
            }
        };

        self.player.telemetry.emit(
            &self.player.player_id,
            Some(&self.session_id),
            TelemetryKind::ActAccepted,
            json!({
                "trace_id": trace_id,
                "action_handle": act_res.action_handle,
                "state_version": act_res.state_version,
            }),
        );
        Ok(act_res)
    }

    /// Processes an incoming `ogap/decision_frame` through the Fast Brain + Playbook selector.
    pub async fn handle_decision_frame(
        &self,
        frame: DecisionFrame,
    ) -> Result<DecisionHandlingOutcome> {
        self.player.telemetry.emit(
            &self.player.player_id,
            Some(&self.session_id),
            TelemetryKind::DecisionFrame,
            json!({
                "frame_id": frame.frame_id,
                "context_id": frame.context_id,
                "state_version": frame.state_version,
                "ttl_ms": frame.ttl_ms,
            }),
        );

        // Defer if SlowOverride or EscalatingHold lease is currently held and unexpired
        {
            let mut st = self.state.lock().await;
            match st.lease {
                ControlLeaseState::SlowOverride { expires_at, .. } => {
                    if Utc::now() < expires_at {
                        return Ok(DecisionHandlingOutcome::DeferredBySlowOverride);
                    }
                    self.set_lease_locked(&mut st, ControlLeaseState::Fast, "slow_override_expired");
                }
                ControlLeaseState::EscalatingHold { since, .. } => {
                    let hold_ttl = Duration::milliseconds(self.risk_cfg.slow_override_ttl_ms);
                    if Utc::now() - since < hold_ttl {
                        return Ok(DecisionHandlingOutcome::DeferredBySlowOverride);
                    }
                    self.set_lease_locked(
                        &mut st,
                        ControlLeaseState::Fast,
                        "escalating_hold_expired",
                    );
                }
                ControlLeaseState::Fast => {}
            }
        }

        // Build bounded candidates: Top-K game-scoped Playbooks + legal atomic actions + escalate_unknown
        let playbooks = {
            let mem = self
                .player
                .memory
                .lock()
                .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;
            mem.top_active_playbooks(
                &self.manifest.game_id,
                &frame.context_id,
                self.risk_cfg.max_playbooks_per_frame,
            )?
        };

        let mut candidates = Vec::new();
        for pb in playbooks {
            if let Some(first_step) = pb.steps.first()
                && frame.available_atomic_actions.contains(&first_step.action_name)
            {
                candidates.push(DecisionCandidate {
                    id: format!("playbook:{}", pb.id),
                    kind: CandidateKind::Playbook,
                    action_name: first_step.action_name.clone(),
                    description: format!(
                        "Playbook `{}` (score={:.2}, wins={}/{}, note={})",
                        pb.name, pb.avg_outcome_score, pb.successes, pb.attempts, pb.last_causal_note
                    ),
                    playbook_id: Some(pb.id),
                    sequence_steps: Some(pb.steps),
                });
            }
        }

        for act_name in &frame.available_atomic_actions {
            candidates.push(DecisionCandidate {
                id: format!("atomic:{act_name}"),
                kind: CandidateKind::Atomic,
                action_name: act_name.clone(),
                description: self
                    .manifest
                    .action_spec(act_name)
                    .map(|s| s.description.clone())
                    .unwrap_or_else(|| act_name.clone()),
                playbook_id: None,
                sequence_steps: None,
            });
        }

        candidates.push(DecisionCandidate {
            id: ESCALATE_UNKNOWN_CANDIDATE.into(),
            kind: CandidateKind::EscalateUnknown,
            action_name: ESCALATE_UNKNOWN_CANDIDATE.into(),
            description: "Situation unfamiliar or risky; hold and escalate to slow brain".into(),
            playbook_id: None,
            sequence_steps: None,
        });

        let current_stance = self.state.lock().await.active_stance.clone();
        let answer = self
            .decision_brain
            .decide(&DecisionQuery {
                frame: frame.clone(),
                candidates: candidates.clone(),
                active_stance: current_stance,
            })
            .await?;

        // Local stale-frame drop before hitting the wire
        let elapsed_ms = (Utc::now() - frame.issued_at).num_milliseconds();
        if elapsed_ms > frame.ttl_ms as i64 {
            return Ok(DecisionHandlingOutcome::DroppedStaleLocal);
        }

        // Escalate on explicit `escalate_unknown` or low confidence
        if answer.chosen_candidate_id == ESCALATE_UNKNOWN_CANDIDATE
            || answer.confidence < self.risk_cfg.min_fast_confidence
        {
            self.player.telemetry.emit(
                &self.player.player_id,
                Some(&self.session_id),
                TelemetryKind::DecisionReply,
                json!({
                    "frame_id": frame.frame_id,
                    "chosen_candidate": answer.chosen_candidate_id,
                    "escalated": true,
                    "confidence": answer.confidence,
                    "latency_ms": answer.latency_ms,
                    "usage": answer.usage,
                }),
            );
            let reason = format!(
                "decision_escalated: chosen={} conf={:.2} tag={}",
                answer.chosen_candidate_id, answer.confidence, answer.rationale_tag
            );
            let handles_to_cancel: Vec<String> = {
                let mut st = self.state.lock().await;
                // Re-check lease under lock to avoid TOCTOU when concurrent DecisionFrames race
                if let ControlLeaseState::EscalatingHold { since, .. } = &st.lease
                    && Utc::now() - *since < Duration::milliseconds(self.risk_cfg.slow_override_ttl_ms)
                {
                    return Ok(DecisionHandlingOutcome::DeferredBySlowOverride);
                }
                self.set_lease_locked(
                    &mut st,
                    ControlLeaseState::EscalatingHold {
                        since: Utc::now(),
                        reason: reason.clone(),
                    },
                    "fast_brain_escalate",
                );
                st.active_fast_handles.drain().map(|(_, h)| h).collect()
            };
            for h in handles_to_cancel {
                let _ = self
                    .plugin
                    .cancel(CancelParams {
                        session_id: self.session_id.clone(),
                        action_handle: h,
                        reason: "escalating_hold".into(),
                    })
                    .await;
            }

            // Wake slow brain asynchronously/directly with taint-separated context + scoped memory recall
            let untrusted = frame
                .untrusted_fields
                .map(|m| {
                    vec![UntrustedSnippet {
                        source: "decision_frame".into(),
                        payload: Value::Object(m),
                    }]
                })
                .unwrap_or_default();
            let recalled_memories = {
                if let Ok(mem) = self.player.memory.lock() {
                    mem.recall_for_deliberation(
                        &frame.context_id,
                        Some(&self.manifest.game_id),
                        4,
                        4,
                    )
                    .unwrap_or_default()
                } else {
                    vec![]
                }
            };
            let has_untrusted = !untrusted.is_empty();
            let esc_started = std::time::Instant::now();
            match self
                .player
                .slow_brain
                .deliberate(&SlowBrainRequest {
                    player_id: self.player.player_id.clone(),
                    game_id: Some(self.manifest.game_id.clone()),
                    trigger_reason: reason.clone(),
                    trusted_context: Value::Object(frame.trusted_preconditions),
                    untrusted_inputs: untrusted,
                    memory_excerpts: recalled_memories,
                    available_actions: frame.available_atomic_actions,
                    player_foundation: None,
                })
                .await
            {
                Ok(resp) => {
                    self.player.telemetry.emit(
                        &self.player.player_id,
                        Some(&self.session_id),
                        TelemetryKind::SlowBrainDeliberation,
                        json!({
                            "source": "escalation",
                            "frame_id": frame.frame_id,
                            "provider": resp.provider_tag,
                            "latency_ms": esc_started.elapsed().as_millis() as u64,
                            "ok": true,
                            "proposed_actions": resp.proposed_actions.len(),
                            "thought_summary": resp.thought_summary,
                            "usage": resp.usage,
                        }),
                    );
                    if resp.active_stance.is_some() {
                        self.set_active_stance(resp.active_stance).await;
                    }
                    if !resp.memory_writes.is_empty()
                        && let Ok(mem) = self.player.memory.lock()
                    {
                        for mw in &resp.memory_writes {
                            let scope = if mw.scope == "game" {
                                crate::memory::MemoryScope::Game(self.manifest.game_id.clone())
                            } else {
                                crate::memory::MemoryScope::Global
                            };
                            let _ = mem.save_memory_scoped(
                                scope,
                                &self.manifest.game_id,
                                crate::memory::MemoryLayer::Episodic,
                                crate::memory::Provenance::SelfReflection,
                                &mw.entities,
                                &mw.content,
                                0.6,
                            );
                        }
                    }
                    for act in resp.proposed_actions {
                        let trace_id = format!("esc_{}", Uuid::new_v4().simple());
                        let _ = self
                            .execute_slow_action_with_context(
                                trace_id,
                                act.action_name,
                                act.args,
                                None,
                                has_untrusted,
                            )
                            .await;
                    }
                }
                Err(e) => {
                    self.player.telemetry.emit(
                        &self.player.player_id,
                        Some(&self.session_id),
                        TelemetryKind::SlowBrainDeliberation,
                        json!({
                            "source": "escalation",
                            "frame_id": frame.frame_id,
                            "latency_ms": esc_started.elapsed().as_millis() as u64,
                            "ok": false,
                            "error": e.to_string(),
                        }),
                    );
                }
            }

            return Ok(DecisionHandlingOutcome::EscalatedToSlowBrain { reason });
        }

        let chosen = candidates
            .into_iter()
            .find(|c| c.id == answer.chosen_candidate_id)
            .ok_or_else(|| {
                HarnessError::Adapter(format!(
                    "decision brain returned unknown candidate: {}",
                    answer.chosen_candidate_id
                ))
            })?;

        let spec = self.manifest.action_spec(&chosen.action_name).ok_or_else(|| {
            HarnessError::ParityViolation(format!(
                "chosen action `{}` not declared in manifest",
                chosen.action_name
            ))
        })?;

        // Enforce risk governor (fast brain may NEVER invoke high_value / irreversible)
        {
            let mut st = self.state.lock().await;
            self.enforce_risk_locked(&mut st, spec, true, false)?;
        }

        let trace_id = format!("fast_{}", Uuid::new_v4().simple());
        let reply = match self
            .plugin
            .decision_reply(DecisionReplyParams {
                session_id: self.session_id.clone(),
                frame_id: frame.frame_id.clone(),
                trace_id: trace_id.clone(),
                expected_state_version: frame.state_version,
                chosen_action: chosen.action_name.clone(),
                sequence_steps: chosen.sequence_steps,
                confidence: answer.confidence,
            })
            .await
        {
            Ok(r) => r,
            Err(e) => {
                self.player.telemetry.emit(
                    &self.player.player_id,
                    Some(&self.session_id),
                    TelemetryKind::ActRejected,
                    json!({
                        "trace_id": trace_id,
                        "frame_id": frame.frame_id,
                        "action_name": chosen.action_name,
                        "code": e.code,
                        "message": e.message,
                        "source": "fast_brain",
                    }),
                );
                return Err(HarnessError::Adapter(format!(
                    "decision_reply error {}: {}",
                    e.code, e.message
                )));
            }
        };

        {
            let mut st = self.state.lock().await;
            st.active_fast_handles
                .insert(spec.concurrency_group.clone(), reply.action_handle.clone());
            if let Some(pb_id) = chosen.playbook_id {
                st.handle_to_playbook
                    .insert(reply.action_handle.clone(), pb_id);
            }
        }

        self.player.telemetry.emit(
            &self.player.player_id,
            Some(&self.session_id),
            TelemetryKind::DecisionReply,
            json!({
                "frame_id": frame.frame_id,
                "chosen_candidate": chosen.id,
                "action_handle": reply.action_handle,
                "playbook_id": chosen.playbook_id,
                "confidence": answer.confidence,
                "latency_ms": answer.latency_ms,
                "usage": answer.usage,
            }),
        );

        Ok(DecisionHandlingOutcome::Dispatched {
            action_handle: reply.action_handle,
            playbook_id: chosen.playbook_id,
        })
    }

    /// Closes the Playbook causal feedback loop when `ogap/action_result` arrives.
    pub async fn handle_action_result(&self, result: ActionResultNotification) -> Result<()> {
        self.player.telemetry.emit(
            &self.player.player_id,
            Some(&self.session_id),
            TelemetryKind::ActionResult,
            serde_json::to_value(&result)?,
        );

        let maybe_pb_id = {
            let mut st = self.state.lock().await;
            st.active_fast_handles
                .retain(|_, handle| handle != &result.action_handle);
            st.handle_to_playbook.remove(&result.action_handle)
        };

        if let Some(pb_id) = maybe_pb_id {
            let (success, score) = match result.status {
                ActionExecutionStatus::Completed => (true, 1.0),
                ActionExecutionStatus::Interrupted => (false, 0.3),
                ActionExecutionStatus::Failed => (false, 0.0),
            };
            let note = result
                .causal_trace
                .interruption_reason
                .clone()
                .unwrap_or_else(|| format!("{:?} ({} steps)", result.status, result.completed_steps));
            let mem = self
                .player
                .memory
                .lock()
                .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;
            mem.record_playbook_outcome(pb_id, success, score, &note)?;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    use crate::brain::{
        DisabledDecisionBrain, MockSlowBrain, RuleMockDecisionBrain, SlowBrainResponse,
    };
    use crate::memory::PlayerMemoryStore;
    use crate::runtime::InMemoryContactChannel;
    use crate::telemetry::InMemoryTelemetrySink;

    fn make_player() -> (Arc<PlayerRuntime>, Arc<InMemoryTelemetrySink>) {
        let mem = Arc::new(StdMutex::new(PlayerMemoryStore::open_in_memory().unwrap()));
        let slow = Arc::new(MockSlowBrain {
            fixed_response: SlowBrainResponse {
                thought_summary: "deliberated".into(),
                provider_tag: "mock_slow".into(),
                ..Default::default()
            },
            fail_always: false,
        });
        let sink = InMemoryTelemetrySink::new();
        let contact = InMemoryContactChannel::new(10);
        let rt = PlayerRuntime::new("ai_tester", mem, slow, sink.clone(), contact);
        (rt, sink)
    }

    fn test_auth() -> PlayerAuth {
        PlayerAuth {
            kind: PlayerAuthKind::PlayerCredentials,
            account_id: "ai_tester".into(),
            secret: "secret_123".into(),
        }
    }

    #[tokio::test]
    async fn slow_override_preempts_fast_action_and_restores_lease() {
        let (player, sink) = make_player();
        let plugin = Arc::new(MockOgapPlugin::new());
        let fast = Arc::new(RuleMockDecisionBrain {
            preferred_candidate: Some("atomic:channel_cast".into()),
            confidence: 0.9,
            simulated_delay_ms: 0,
        });
        let session = SessionRuntime::connect(
            player,
            plugin.clone(),
            fast,
            test_auth(),
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();

        let frame = plugin.emit_decision_frame(2000, Utc::now()).await.unwrap();
        let outcome = session.handle_decision_frame(frame).await.unwrap();
        assert!(matches!(outcome, DecisionHandlingOutcome::Dispatched { .. }));

        // Slow brain issues action in the same concurrency_group ("combat"), preempting fast handle
        let act = session
            .execute_slow_action(
                "slow_preempt_1".into(),
                "channel_cast".into(),
                serde_json::from_value(json!({"duration_ms": 50})).unwrap(),
                None,
            )
            .await
            .unwrap();
        assert!(act.accepted);
        assert_eq!(session.lease_state().await, ControlLeaseState::Fast);

        let records = sink.snapshot();
        assert!(records.iter().any(|r| r.kind == TelemetryKind::CancelIssued));
        assert!(
            records
                .iter()
                .filter(|r| r.kind == TelemetryKind::LeaseTransition)
                .count()
                >= 2
        );
    }

    #[tokio::test]
    async fn disabled_decision_brain_gracefully_escalates_to_slow_hold() {
        let (player, _) = make_player();
        let plugin = Arc::new(MockOgapPlugin::new());
        let session = SessionRuntime::connect(
            player,
            plugin.clone(),
            Arc::new(DisabledDecisionBrain),
            test_auth(),
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();

        let frame = plugin.emit_decision_frame(2000, Utc::now()).await.unwrap();
        let outcome = session.handle_decision_frame(frame).await.unwrap();
        assert!(matches!(
            outcome,
            DecisionHandlingOutcome::EscalatedToSlowBrain { .. }
        ));
        assert!(matches!(
            session.lease_state().await,
            ControlLeaseState::EscalatingHold { .. }
        ));
    }

    #[tokio::test]
    async fn stale_decision_frame_is_dropped_locally_when_rtt_exceeds_ttl() {
        let (player, _) = make_player();
        let plugin = Arc::new(MockOgapPlugin::new());
        let slow_fast = Arc::new(RuleMockDecisionBrain {
            preferred_candidate: Some("atomic:move_to".into()),
            confidence: 0.9,
            simulated_delay_ms: 80,
        });
        let session = SessionRuntime::connect(
            player,
            plugin.clone(),
            slow_fast,
            test_auth(),
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();

        let frame = plugin.emit_decision_frame(50, Utc::now()).await.unwrap();
        let outcome = session.handle_decision_frame(frame).await.unwrap();
        assert_eq!(outcome, DecisionHandlingOutcome::DroppedStaleLocal);
    }

    #[tokio::test]
    async fn playbook_causal_feedback_loop_updates_playbook_stats() {
        let (player, _) = make_player();
        let pb_id = {
            let mem = player.memory.lock().unwrap();
            mem.upsert_playbook(
                "sandbox-mock-2d",
                "tactical_encounter",
                "evasive_step",
                &json!({"threat_nearby": true}),
                &[SequenceStep {
                    action_name: "move_to".into(),
                    args: Map::new(),
                    abort_on_event: vec!["stun".into()],
                }],
            )
            .unwrap()
        };

        let plugin = Arc::new(MockOgapPlugin::new());
        let mut rx = plugin.subscribe_notifications();
        let fast = Arc::new(RuleMockDecisionBrain {
            preferred_candidate: Some(format!("playbook:{pb_id}")),
            confidence: 0.92,
            simulated_delay_ms: 0,
        });
        let session = SessionRuntime::connect(
            player.clone(),
            plugin.clone(),
            fast,
            test_auth(),
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();

        let frame = plugin.emit_decision_frame(2000, Utc::now()).await.unwrap();
        let outcome = session.handle_decision_frame(frame).await.unwrap();
        let handle = match outcome {
            DecisionHandlingOutcome::Dispatched {
                action_handle,
                playbook_id,
            } => {
                assert_eq!(playbook_id, Some(pb_id));
                action_handle
            }
            other => panic!("expected Dispatched, got {other:?}"),
        };

        // Drain notifications until matching ogap/action_result arrives
        let mut processed = false;
        for _ in 0..5 {
            if let Ok(notif) = tokio::time::timeout(std::time::Duration::from_secs(1), rx.recv())
                .await
                .unwrap()
                && notif.method == METHOD_ACTION_RESULT
            {
                let ar: ActionResultNotification = serde_json::from_value(notif.params).unwrap();
                if ar.action_handle == handle {
                    session.handle_action_result(ar).await.unwrap();
                    processed = true;
                    break;
                }
            }
        }
        assert!(processed, "expected ActionResultNotification for playbook");

        let top = player
            .memory
            .lock()
            .unwrap()
            .top_active_playbooks("sandbox-mock-2d", "tactical_encounter", 5)
            .unwrap();
        assert_eq!(top[0].attempts, 1);
        assert_eq!(top[0].successes, 1);
    }

    #[tokio::test]
    async fn risk_governor_enforces_deterministic_high_value_cap() {
        let (player, _) = make_player();
        let plugin = Arc::new(MockOgapPlugin::new());
        let cfg = RiskGovernorConfig {
            max_high_value_per_hour: 1,
            ..Default::default()
        };
        let session = SessionRuntime::connect(
            player,
            plugin,
            Arc::new(DisabledDecisionBrain),
            test_auth(),
            cfg,
        )
        .await
        .unwrap();

        let ok1 = session
            .execute_slow_action(
                "hv_1".into(),
                "transfer_currency".into(),
                serde_json::from_value(json!({"recipient": "Bob", "amount": 10})).unwrap(),
                None,
            )
            .await;
        assert!(ok1.is_ok());

        let err2 = session
            .execute_slow_action(
                "hv_2".into(),
                "transfer_currency".into(),
                serde_json::from_value(json!({"recipient": "Bob", "amount": 10})).unwrap(),
                None,
            )
            .await;
        assert!(err2.is_err());
    }

    #[tokio::test]
    async fn anti_scam_guard_blocks_high_value_transfer_triggered_by_untrusted_input() {
        let (player, _) = make_player();
        let plugin = Arc::new(MockOgapPlugin::new());
        let session = SessionRuntime::connect(
            player,
            plugin,
            Arc::new(DisabledDecisionBrain),
            test_auth(),
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();

        // Even on the very first transfer (well below hourly cap), a transfer directly triggered
        // by untrusted stranger input (e.g. a gold-begging whisper) MUST be blocked deterministically.
        let blocked = session
            .execute_slow_action_with_context(
                "scam_1".into(),
                "transfer_currency".into(),
                serde_json::from_value(json!({"recipient": "Stranger", "amount": 5000})).unwrap(),
                None,
                true,
            )
            .await;
        assert!(blocked.is_err());
        assert!(blocked.unwrap_err().to_string().contains("anti-scam guard"));

        // Normal non-high-value actions (e.g. walking away or replying) remain completely allowed.
        let walk_away = session
            .execute_slow_action_with_context(
                "walk_1".into(),
                "move_to".into(),
                serde_json::from_value(json!({"x": 10, "y": 20})).unwrap(),
                None,
                true,
            )
            .await;
        assert!(walk_away.is_ok());

        // Self-initiated high-value action (not triggered by untrusted stranger input) still works.
        let self_init = session
            .execute_slow_action_with_context(
                "self_hv_1".into(),
                "transfer_currency".into(),
                serde_json::from_value(json!({"recipient": "TrustedFriend", "amount": 10}))
                    .unwrap(),
                None,
                false,
            )
            .await;
        assert!(self_init.is_ok());
    }

    #[tokio::test]
    async fn escalation_recalls_memories_and_propagates_active_stance_to_fast_brain() {
        struct RecordingSlowBrain {
            seen_memories: std::sync::Mutex<usize>,
        }
        #[async_trait::async_trait]
        impl crate::brain::SlowBrainProvider for RecordingSlowBrain {
            async fn deliberate(&self, req: &SlowBrainRequest) -> Result<SlowBrainResponse> {
                *self.seen_memories.lock().unwrap() = req.memory_excerpts.len();
                Ok(SlowBrainResponse {
                    thought_summary: "save big cooldowns".into(),
                    active_stance: Some("Save MP for boss phase 2".into()),
                    provider_tag: "recording".into(),
                    ..Default::default()
                })
            }
        }

        let slow = Arc::new(RecordingSlowBrain {
            seen_memories: std::sync::Mutex::new(0),
        });
        let store = PlayerMemoryStore::open_in_memory().unwrap();
        store
            .save_memory_scoped(
                crate::MemoryScope::Game("sandbox-mock-2d".into()),
                "sandbox-mock-2d",
                crate::MemoryLayer::Episodic,
                crate::Provenance::SelfReflection,
                "boss,combat",
                "Boss enraged at 30% HP in combat",
                0.8,
            )
            .unwrap();
        let mem = Arc::new(StdMutex::new(store));
        let sink = InMemoryTelemetrySink::new();
        let contact = InMemoryContactChannel::new(10);
        let player = PlayerRuntime::new("p1", mem, slow.clone(), sink, contact);
        let plugin = Arc::new(MockOgapPlugin::new());
        let session = SessionRuntime::connect(
            player,
            plugin,
            Arc::new(DisabledDecisionBrain),
            test_auth(),
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();

        let frame = DecisionFrame {
            session_id: session.session_id.clone(),
            frame_id: "frm_esc_mem".into(),
            context_id: "combat".into(),
            state_version: 1,
            ttl_ms: 2000,
            issued_at: Utc::now(),
            trusted_preconditions: Map::new(),
            untrusted_fields: None,
            available_atomic_actions: vec!["move_to".into()],
        };
        let out = session.handle_decision_frame(frame).await.unwrap();
        assert!(matches!(out, DecisionHandlingOutcome::EscalatedToSlowBrain { .. }));
        assert!(*slow.seen_memories.lock().unwrap() >= 1);
        assert_eq!(
            session.active_stance().await.as_deref(),
            Some("Save MP for boss phase 2")
        );
    }

    #[tokio::test]
    async fn cartridge_catalog_enforces_operator_allowlist_and_graceful_disconnect() {
        let catalog = CartridgeCatalog::new(vec![
            CartridgeEntry {
                game_id: "sandbox_a".into(),
                display_name: "Sandbox A".into(),
                plugin_ws: "mock".into(),
                description: "Local sandbox".into(),
                enabled: true,
            },
            CartridgeEntry {
                game_id: "disabled_game".into(),
                display_name: "Disabled".into(),
                plugin_ws: "ws://127.0.0.1:9999".into(),
                description: "".into(),
                enabled: false,
            },
        ]);
        assert!(catalog.find_enabled("sandbox_a").is_some());
        assert!(catalog.find_enabled("disabled_game").is_none());
        assert!(catalog.find_enabled("unauthorized_game").is_none());
        assert_eq!(catalog.summary_for_brain().len(), 1);

        let (player, sink) = make_player();
        let plugin = Arc::new(MockOgapPlugin::new());
        let session = SessionRuntime::connect(
            player,
            plugin,
            Arc::new(DisabledDecisionBrain),
            test_auth(),
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();
        session.set_active_stance(Some("testing".into())).await;
        let _ = session.graceful_disconnect("done playing").await.unwrap();
        assert!(session.active_stance().await.is_none());
        let records = sink.snapshot();
        assert!(records.iter().any(|r| {
            r.kind == TelemetryKind::Event && r.payload["kind"] == "session_unmounted"
        }));
    }

    #[tokio::test]
    async fn act_rejected_emits_telemetry_with_args_and_escalating_hold_debounces() {
        let (player, sink) = make_player();
        let plugin = Arc::new(MockOgapPlugin::new());
        let session = SessionRuntime::connect(
            player,
            plugin.clone(),
            Arc::new(DisabledDecisionBrain),
            test_auth(),
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();

        // Trigger a synchronous rejection (stale expected_state_version -> -32003)
        let mut args = Map::new();
        args.insert("x".into(), json!(42));
        let err = session
            .execute_slow_action("tr_rej".into(), "move_to".into(), args, Some(999_999))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("-32003"));

        let records = sink.snapshot();
        assert!(records.iter().any(|r| {
            r.kind == TelemetryKind::ActIssued
                && r.payload["trace_id"] == "tr_rej"
                && r.payload["args"]["x"] == 42
        }));
        assert!(records.iter().any(|r| {
            r.kind == TelemetryKind::ActRejected
                && r.payload["trace_id"] == "tr_rej"
                && r.payload["code"] == -32003
                && r.payload["args"]["x"] == 42
        }));

        // First escalation sets EscalatingHold; immediate second frame must be deferred (debounced)
        let f1 = plugin.emit_decision_frame(2000, Utc::now()).await.unwrap();
        let out1 = session.handle_decision_frame(f1).await.unwrap();
        assert!(matches!(
            out1,
            DecisionHandlingOutcome::EscalatedToSlowBrain { .. }
        ));
        let f2 = plugin.emit_decision_frame(2000, Utc::now()).await.unwrap();
        let out2 = session.handle_decision_frame(f2).await.unwrap();
        assert_eq!(out2, DecisionHandlingOutcome::DeferredBySlowOverride);
    }
}
