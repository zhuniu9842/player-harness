//! OGAP v0.2 domain structures matching `spec/schemas/*.schema.json`.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

// ---------------- Handshake & Keepalive ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerAuthKind {
    PlayerCredentials,
    PlayerToken,
}

/// Strictly player-only auth envelope. Unknown/admin/gm/db fields fail deserialization closed.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerAuth {
    pub kind: PlayerAuthKind,
    pub account_id: String,
    pub secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HandshakeParams {
    pub protocol_ver: String,
    pub auth: PlayerAuth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_acked_seq: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HandshakeResult {
    pub session_id: String,
    pub protocol_ver: String,
    pub resync_required: bool,
    pub state_version: u64,
    pub manifest: GameManifest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PingParams {
    pub session_id: String,
    pub client_time: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PongResult {
    pub session_id: String,
    pub server_time: DateTime<Utc>,
}

// ---------------- Manifest ----------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Genre {
    ActionRpg,
    Sandbox,
    TurnBased,
    Strategy,
    Social,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TickMode {
    Realtime,
    TurnBased,
    Hybrid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modality {
    Json,
    Text,
    ImageRef,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObservationChannel {
    pub name: String,
    pub description: String,
    pub modality: Modality,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_hint_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    Normal,
    HighValue,
    Irreversible,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RateLimitEnforcer {
    Plugin,
    Server,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RateLimitSpec {
    pub enforced_by: RateLimitEnforcer,
    pub min_interval_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub concurrency_group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modal_lock: Option<String>,
    pub risk_tier: RiskTier,
    pub interruptible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit: Option<RateLimitSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    High,
    Normal,
    Low,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventSpec {
    pub kind: String,
    pub default_urgency: Urgency,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionContextSpec {
    pub context_id: String,
    pub cadence_ms: u64,
    pub default_ttl_ms: u64,
    pub atomic_action_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParityTier {
    VisualOnly,
    ClientWireData,
    FirstPartyNative,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParityDeclaration {
    pub tier: ParityTier,
    pub visibility_boundary: String,
    pub rule_enforcement: String,
    pub server_modifications: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameManifest {
    pub game_id: String,
    pub game_version: String,
    pub genre: Genre,
    pub tick_mode: TickMode,
    pub observation_channels: Vec<ObservationChannel>,
    pub actions: Vec<ActionSpec>,
    pub events: Vec<EventSpec>,
    #[serde(default)]
    pub decision_contexts: Vec<DecisionContextSpec>,
    pub parity_declaration: ParityDeclaration,
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestValidationError {
    #[error("game_id must not be empty")]
    EmptyGameId,
    #[error("visibility_boundary must be \"player_visible_only\", got \"{0}\"")]
    InvalidVisibilityBoundary(String),
    #[error("rule_enforcement must be \"native_game_rules\", got \"{0}\"")]
    InvalidRuleEnforcement(String),
    #[error("duplicate {kind} name: \"{name}\"")]
    DuplicateName { kind: &'static str, name: String },
    #[error("observation channel \"{0}\" refresh_hint_ms must be >= 16")]
    InvalidRefreshHint(String),
    #[error("decision context \"{0}\" cadence_ms and default_ttl_ms must be >= 50")]
    InvalidDecisionCadence(String),
    #[error("decision context \"{context_id}\" references undeclared action \"{action}\"")]
    UnknownDecisionAction { context_id: String, action: String },
    #[error("action \"{0}\" input_schema must be a JSON object")]
    InvalidInputSchema(String),
}

impl GameManifest {
    /// Validates semantic and schema invariants from `spec/schemas/manifest.schema.json`.
    pub fn validate(&self) -> Result<(), ManifestValidationError> {
        if self.game_id.trim().is_empty() {
            return Err(ManifestValidationError::EmptyGameId);
        }
        if self.parity_declaration.visibility_boundary != "player_visible_only" {
            return Err(ManifestValidationError::InvalidVisibilityBoundary(
                self.parity_declaration.visibility_boundary.clone(),
            ));
        }
        if self.parity_declaration.rule_enforcement != "native_game_rules" {
            return Err(ManifestValidationError::InvalidRuleEnforcement(
                self.parity_declaration.rule_enforcement.clone(),
            ));
        }

        let mut ch_names = HashSet::new();
        for ch in &self.observation_channels {
            if !ch_names.insert(ch.name.as_str()) {
                return Err(ManifestValidationError::DuplicateName {
                    kind: "observation_channel",
                    name: ch.name.clone(),
                });
            }
            if let Some(ms) = ch.refresh_hint_ms
                && ms < 16
            {
                return Err(ManifestValidationError::InvalidRefreshHint(ch.name.clone()));
            }
        }

        let mut action_names = HashSet::new();
        for act in &self.actions {
            if !action_names.insert(act.name.as_str()) {
                return Err(ManifestValidationError::DuplicateName {
                    kind: "action",
                    name: act.name.clone(),
                });
            }
            if !act.input_schema.is_object() {
                return Err(ManifestValidationError::InvalidInputSchema(act.name.clone()));
            }
        }

        let mut evt_kinds = HashSet::new();
        for evt in &self.events {
            if !evt_kinds.insert(evt.kind.as_str()) {
                return Err(ManifestValidationError::DuplicateName {
                    kind: "event",
                    name: evt.kind.clone(),
                });
            }
        }

        for ctx in &self.decision_contexts {
            if ctx.cadence_ms < 50 || ctx.default_ttl_ms < 50 {
                return Err(ManifestValidationError::InvalidDecisionCadence(
                    ctx.context_id.clone(),
                ));
            }
            for act in &ctx.atomic_action_names {
                if !action_names.contains(act.as_str()) {
                    return Err(ManifestValidationError::UnknownDecisionAction {
                        context_id: ctx.context_id.clone(),
                        action: act.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    pub fn action_spec(&self, name: &str) -> Option<&ActionSpec> {
        self.actions.iter().find(|a| a.name == name)
    }
}

// ---------------- Observation & Taint-Separated Events ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageRef {
    pub uri: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObserveParams {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObserveResult {
    pub session_id: String,
    pub channel: String,
    pub state_version: u64,
    pub captured_at: DateTime<Utc>,
    pub trusted_meta: Map<String, Value>,
    #[serde(default)]
    pub untrusted_fields: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_ref: Option<ImageRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OgapEvent {
    pub session_id: String,
    pub event_id: String,
    pub seq: u64,
    pub state_version: u64,
    pub kind: String,
    pub urgency: Urgency,
    pub at: DateTime<Utc>,
    pub trusted_meta: Map<String, Value>,
    #[serde(default)]
    pub untrusted_fields: Map<String, Value>,
}

// ---------------- Action, Cancel & Causal ActionResult ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SequenceStep {
    pub action_name: String,
    #[serde(default)]
    pub args: Map<String, Value>,
    #[serde(default)]
    pub abort_on_event: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActParams {
    pub session_id: String,
    pub trace_id: String,
    pub action_name: String,
    #[serde(default)]
    pub args: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_state_version: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence_steps: Option<Vec<SequenceStep>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActResult {
    pub accepted: bool,
    pub action_handle: String,
    pub state_version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelParams {
    pub session_id: String,
    pub action_handle: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelResult {
    pub canceled: bool,
    pub action_handle: String,
    pub state_version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionExecutionStatus {
    Completed,
    Interrupted,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CausalTrace {
    pub pre_state_summary: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption_reason: Option<String>,
    pub post_state_summary: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionResultNotification {
    pub session_id: String,
    pub action_handle: String,
    pub trace_id: String,
    pub status: ActionExecutionStatus,
    pub completed_steps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_step: Option<u32>,
    pub causal_trace: CausalTrace,
    pub state_version: u64,
    pub at: DateTime<Utc>,
}

// ---------------- Decision Frame & Reply ----------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionFrame {
    pub session_id: String,
    pub frame_id: String,
    pub context_id: String,
    pub state_version: u64,
    pub ttl_ms: u64,
    pub issued_at: DateTime<Utc>,
    pub trusted_preconditions: Map<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untrusted_fields: Option<Map<String, Value>>,
    pub available_atomic_actions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionReplyParams {
    pub session_id: String,
    pub frame_id: String,
    pub trace_id: String,
    pub expected_state_version: u64,
    pub chosen_action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence_steps: Option<Vec<SequenceStep>>,
    pub confidence: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionReplyResult {
    pub accepted: bool,
    pub action_handle: String,
    pub state_version: u64,
}
