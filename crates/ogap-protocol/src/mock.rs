//! OGAP v0.2 plugin trait, clean in-memory `MockOgapPlugin`, and WebSocket JSON-RPC 2.0 server.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, broadcast};
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

use crate::rpc::*;
use crate::types::*;

/// Trait implemented by any OGAP v0.2 game adapter (in-process or bridged).
#[async_trait]
pub trait OgapPlugin: Send + Sync {
    async fn handshake(&self, params: HandshakeParams) -> Result<HandshakeResult, JsonRpcError>;
    async fn ping(&self, params: PingParams) -> Result<PongResult, JsonRpcError>;
    async fn manifest(&self, session_id: &str) -> Result<GameManifest, JsonRpcError>;
    async fn observe(&self, params: ObserveParams) -> Result<ObserveResult, JsonRpcError>;
    async fn act(&self, params: ActParams) -> Result<ActResult, JsonRpcError>;
    async fn cancel(&self, params: CancelParams) -> Result<CancelResult, JsonRpcError>;
    async fn decision_reply(
        &self,
        params: DecisionReplyParams,
    ) -> Result<DecisionReplyResult, JsonRpcError>;
    fn subscribe_notifications(&self) -> broadcast::Receiver<JsonRpcNotification>;
}

struct ActiveAction {
    trace_id: String,
    action_name: String,
    interruptible: bool,
    abort_tx: Option<tokio::sync::oneshot::Sender<String>>,
}

struct MockState {
    session_id: Option<String>,
    account_id: Option<String>,
    state_version: u64,
    seq: u64,
    x: i32,
    y: i32,
    active_modal: Option<String>,
    trace_handles: HashMap<String, ActResult>,
    active_actions: HashMap<String, ActiveAction>,
    decision_frames: HashMap<String, DecisionFrame>,
}

/// Game-agnostic reference OGAP v0.2 mock plugin for conformance testing and harness development.
#[derive(Clone)]
pub struct MockOgapPlugin {
    manifest: GameManifest,
    inner: Arc<Mutex<MockState>>,
    tx: broadcast::Sender<JsonRpcNotification>,
}

impl Default for MockOgapPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl MockOgapPlugin {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(128);
        let manifest = GameManifest {
            game_id: "sandbox-mock-2d".into(),
            game_version: "0.2.0".into(),
            genre: Genre::Sandbox,
            tick_mode: TickMode::Realtime,
            observation_channels: vec![ObservationChannel {
                name: "world_state".into(),
                description: "Visible local scene and nearby entities".into(),
                modality: Modality::Json,
                refresh_hint_ms: Some(100),
            }],
            actions: vec![
                ActionSpec {
                    name: "move_to".into(),
                    description: "Move smoothly to target 2D coordinates".into(),
                    input_schema: json!({
                        "type": "object",
                        "required": ["x", "y"],
                        "properties": {
                            "x": { "type": "integer" },
                            "y": { "type": "integer" }
                        }
                    }),
                    concurrency_group: "locomotion".into(),
                    modal_lock: None,
                    risk_tier: RiskTier::Normal,
                    interruptible: true,
                    estimated_duration_ms: Some(400),
                    rate_limit: Some(RateLimitSpec {
                        enforced_by: RateLimitEnforcer::Plugin,
                        min_interval_ms: 50,
                    }),
                },
                ActionSpec {
                    name: "say_local".into(),
                    description: "Send a chat message to nearby visible players".into(),
                    input_schema: json!({
                        "type": "object",
                        "required": ["text"],
                        "properties": { "text": { "type": "string" } }
                    }),
                    concurrency_group: "speech".into(),
                    modal_lock: None,
                    risk_tier: RiskTier::Normal,
                    interruptible: false,
                    estimated_duration_ms: Some(20),
                    rate_limit: Some(RateLimitSpec {
                        enforced_by: RateLimitEnforcer::Plugin,
                        min_interval_ms: 100,
                    }),
                },
                ActionSpec {
                    name: "channel_cast".into(),
                    description: "Long-running interruptible action for cancel preemption tests"
                        .into(),
                    input_schema: json!({
                        "type": "object",
                        "properties": { "duration_ms": { "type": "integer", "minimum": 50 } }
                    }),
                    concurrency_group: "combat".into(),
                    modal_lock: None,
                    risk_tier: RiskTier::Normal,
                    interruptible: true,
                    estimated_duration_ms: Some(1500),
                    rate_limit: None,
                },
                ActionSpec {
                    name: "transfer_currency".into(),
                    description: "High-value currency transfer requiring CAS state_version".into(),
                    input_schema: json!({
                        "type": "object",
                        "required": ["recipient", "amount"],
                        "properties": {
                            "recipient": { "type": "string" },
                            "amount": { "type": "integer", "minimum": 1 }
                        }
                    }),
                    concurrency_group: "economy".into(),
                    modal_lock: Some("trade_window".into()),
                    risk_tier: RiskTier::HighValue,
                    interruptible: false,
                    estimated_duration_ms: Some(50),
                    rate_limit: None,
                },
            ],
            events: vec![
                EventSpec {
                    kind: "chat_received".into(),
                    default_urgency: Urgency::High,
                    description: "Visible player chat message received".into(),
                },
                EventSpec {
                    kind: "position_changed".into(),
                    default_urgency: Urgency::Low,
                    description: "Player coordinates updated".into(),
                },
            ],
            decision_contexts: vec![DecisionContextSpec {
                context_id: "tactical_encounter".into(),
                cadence_ms: 250,
                default_ttl_ms: 800,
                atomic_action_names: vec!["move_to".into(), "channel_cast".into()],
            }],
            parity_declaration: ParityDeclaration {
                tier: ParityTier::FirstPartyNative,
                visibility_boundary: "player_visible_only".into(),
                rule_enforcement: "native_game_rules".into(),
                server_modifications: vec!["none".into()],
            },
        };

        Self {
            manifest,
            inner: Arc::new(Mutex::new(MockState {
                session_id: None,
                account_id: None,
                state_version: 1,
                seq: 0,
                x: 100,
                y: 200,
                active_modal: None,
                trace_handles: HashMap::new(),
                active_actions: HashMap::new(),
                decision_frames: HashMap::new(),
            })),
            tx,
        }
    }

    /// Emits a `ogap/decision_frame` notification with configurable TTL (used by tests & verifier).
    pub async fn emit_decision_frame(
        &self,
        ttl_ms: u64,
        issued_at: DateTime<Utc>,
    ) -> Result<DecisionFrame, JsonRpcError> {
        let mut st = self.inner.lock().await;
        let session_id = st
            .session_id
            .clone()
            .ok_or_else(|| JsonRpcError::new(ERR_SESSION_EXPIRED, "no active session"))?;
        let mut pre = Map::new();
        pre.insert("x".into(), json!(st.x));
        pre.insert("y".into(), json!(st.y));
        pre.insert("threat_nearby".into(), json!(true));

        let frame = DecisionFrame {
            session_id,
            frame_id: format!("frm_{}", Uuid::new_v4().simple()),
            context_id: "tactical_encounter".into(),
            state_version: st.state_version,
            ttl_ms,
            issued_at,
            trusted_preconditions: pre,
            untrusted_fields: None,
            available_atomic_actions: vec!["move_to".into(), "channel_cast".into()],
        };
        st.decision_frames
            .insert(frame.frame_id.clone(), frame.clone());
        let notif = JsonRpcNotification::new(
            METHOD_DECISION_FRAME,
            serde_json::to_value(&frame).unwrap_or(Value::Null),
        );
        let _ = self.tx.send(notif);
        Ok(frame)
    }

    /// Triggers an untrusted chat event to verify taint separation.
    pub async fn emit_untrusted_chat(&self, sender_id: &str, sender_name: &str, message: &str) {
        let mut st = self.inner.lock().await;
        let Some(session_id) = st.session_id.clone() else {
            return;
        };
        st.seq += 1;
        let mut trusted_meta = Map::new();
        trusted_meta.insert("channel".into(), json!("local"));
        trusted_meta.insert("sender_entity_id".into(), json!(sender_id));
        trusted_meta.insert("scene_id".into(), json!("sandbox:plaza"));

        let mut untrusted_fields = Map::new();
        untrusted_fields.insert("sender_name".into(), json!(sender_name));
        untrusted_fields.insert("message".into(), json!(message));

        let evt = OgapEvent {
            session_id,
            event_id: format!("evt_{}", Uuid::new_v4().simple()),
            seq: st.seq,
            state_version: st.state_version,
            kind: "chat_received".into(),
            urgency: Urgency::High,
            at: Utc::now(),
            trusted_meta,
            untrusted_fields,
        };
        let _ = self.tx.send(JsonRpcNotification::new(
            METHOD_EVENT,
            serde_json::to_value(evt).unwrap_or(Value::Null),
        ));
    }

    fn verify_session(st: &MockState, session_id: &str) -> Result<(), JsonRpcError> {
        if st.session_id.as_deref() == Some(session_id) {
            Ok(())
        } else {
            Err(JsonRpcError::new(
                ERR_SESSION_EXPIRED,
                "invalid or expired session_id",
            ))
        }
    }
}

#[async_trait]
impl OgapPlugin for MockOgapPlugin {
    async fn handshake(&self, params: HandshakeParams) -> Result<HandshakeResult, JsonRpcError> {
        if !is_compatible_protocol_version(&params.protocol_ver) {
            return Err(JsonRpcError::new(
                ERR_INVALID_PARAMS,
                format!("unsupported protocol_ver: {}", params.protocol_ver),
            ));
        }
        if params.auth.account_id.trim().is_empty() || params.auth.secret.trim().is_empty() {
            return Err(JsonRpcError::new(
                ERR_AUTH_FAILED,
                "player account_id and secret are required",
            ));
        }
        let mut st = self.inner.lock().await;
        let resync_required = params.resume_session_id.is_some()
            && params.resume_session_id != st.session_id;
        let sid = st
            .session_id
            .clone()
            .unwrap_or_else(|| format!("sess_{}", Uuid::new_v4().simple()));
        st.session_id = Some(sid.clone());
        st.account_id = Some(params.auth.account_id);
        Ok(HandshakeResult {
            session_id: sid,
            protocol_ver: OGAP_PROTOCOL_VERSION.into(),
            resync_required,
            state_version: st.state_version,
            manifest: self.manifest.clone(),
        })
    }

    async fn ping(&self, params: PingParams) -> Result<PongResult, JsonRpcError> {
        let st = self.inner.lock().await;
        Self::verify_session(&st, &params.session_id)?;
        Ok(PongResult {
            session_id: params.session_id,
            server_time: Utc::now(),
        })
    }

    async fn manifest(&self, session_id: &str) -> Result<GameManifest, JsonRpcError> {
        let st = self.inner.lock().await;
        Self::verify_session(&st, session_id)?;
        Ok(self.manifest.clone())
    }

    async fn observe(&self, params: ObserveParams) -> Result<ObserveResult, JsonRpcError> {
        let st = self.inner.lock().await;
        Self::verify_session(&st, &params.session_id)?;
        let channel = params.channel.unwrap_or_else(|| "world_state".into());
        if !self
            .manifest
            .observation_channels
            .iter()
            .any(|c| c.name == channel)
        {
            return Err(JsonRpcError::new(
                ERR_INVALID_PARAMS,
                format!("unknown observation channel: {channel}"),
            ));
        }

        let mut trusted_meta = Map::new();
        trusted_meta.insert("scene_id".into(), json!("sandbox:plaza"));
        trusted_meta.insert("x".into(), json!(st.x));
        trusted_meta.insert("y".into(), json!(st.y));
        trusted_meta.insert("hp_pct".into(), json!(100));
        trusted_meta.insert("visible_entity_ids".into(), json!(["npc_01", "player_02"]));

        let mut untrusted_fields = Map::new();
        untrusted_fields.insert(
            "nearby_player_names".into(),
            json!({ "player_02": "Merchant_Bob" }),
        );
        untrusted_fields.insert(
            "nearby_shop_signs".into(),
            json!({ "player_02": "Selling potions 50g" }),
        );

        Ok(ObserveResult {
            session_id: params.session_id,
            channel,
            state_version: st.state_version,
            captured_at: Utc::now(),
            trusted_meta,
            untrusted_fields,
            image_ref: None,
        })
    }

    async fn act(&self, params: ActParams) -> Result<ActResult, JsonRpcError> {
        let spec = self.manifest.action_spec(&params.action_name).ok_or_else(|| {
            JsonRpcError::new(
                ERR_FORBIDDEN_OPCODE,
                format!("undeclared or forbidden action: {}", params.action_name),
            )
        })?;

        let mut st = self.inner.lock().await;
        Self::verify_session(&st, &params.session_id)?;

        // Idempotent replay by trace_id
        if let Some(existing) = st.trace_handles.get(&params.trace_id) {
            return Ok(existing.clone());
        }

        // CAS state_version verification
        if let Some(expected) = params.expected_state_version
            && expected != st.state_version
        {
            return Err(JsonRpcError::new(
                ERR_STATE_VERSION_MISMATCH,
                format!(
                    "expected state_version {expected}, actual {}",
                    st.state_version
                ),
            ));
        }

        // Modal lock conflict verification
        if let Some(lock) = &spec.modal_lock
            && let Some(active) = &st.active_modal
            && active != lock
        {
            return Err(JsonRpcError::new(
                ERR_MODAL_LOCK_CONFLICT,
                format!("modal lock conflict: active={active}, requested={lock}"),
            ));
        }

        let handle = format!("act_{}", Uuid::new_v4().simple());
        let mut pre_summary = Map::new();
        pre_summary.insert("x".into(), json!(st.x));
        pre_summary.insert("y".into(), json!(st.y));

        if params.action_name == "channel_cast" {
            let duration_ms = params
                .args
                .get("duration_ms")
                .and_then(Value::as_u64)
                .unwrap_or(1500);
            let (abort_tx, abort_rx) = tokio::sync::oneshot::channel::<String>();
            st.active_actions.insert(
                handle.clone(),
                ActiveAction {
                    trace_id: params.trace_id.clone(),
                    action_name: params.action_name.clone(),
                    interruptible: spec.interruptible,
                    abort_tx: Some(abort_tx),
                },
            );
            let res = ActResult {
                accepted: true,
                action_handle: handle.clone(),
                state_version: st.state_version,
            };
            st.trace_handles.insert(params.trace_id.clone(), res.clone());

            let inner = self.inner.clone();
            let tx = self.tx.clone();
            let session_id = params.session_id.clone();
            let trace_id = params.trace_id.clone();
            let steps_total = params
                .sequence_steps
                .as_ref()
                .map(|s| s.len() as u32)
                .unwrap_or(1);

            tokio::spawn(async move {
                let outcome = tokio::select! {
                    Ok(reason) = abort_rx => Err(reason),
                    _ = tokio::time::sleep(Duration::from_millis(duration_ms)) => Ok(()),
                };
                let mut st = inner.lock().await;
                st.active_actions.remove(&handle);
                st.state_version += 1;
                let mut post_summary = Map::new();
                post_summary.insert("x".into(), json!(st.x));
                post_summary.insert("y".into(), json!(st.y));

                let (status, completed_steps, interruption_reason) = match outcome {
                    Ok(()) => (ActionExecutionStatus::Completed, steps_total, None),
                    Err(reason) => (ActionExecutionStatus::Interrupted, 0, Some(reason)),
                };
                let notif = ActionResultNotification {
                    session_id,
                    action_handle: handle,
                    trace_id,
                    status,
                    completed_steps,
                    failed_step: None,
                    causal_trace: CausalTrace {
                        pre_state_summary: pre_summary,
                        interruption_reason,
                        post_state_summary: post_summary,
                    },
                    state_version: st.state_version,
                    at: Utc::now(),
                };
                let _ = tx.send(JsonRpcNotification::new(
                    METHOD_ACTION_RESULT,
                    serde_json::to_value(notif).unwrap_or(Value::Null),
                ));
            });

            return Ok(res);
        }

        // Immediate actions
        if params.action_name == "move_to" {
            if let Some(nx) = params.args.get("x").and_then(Value::as_i64) {
                st.x = nx as i32;
            }
            if let Some(ny) = params.args.get("y").and_then(Value::as_i64) {
                st.y = ny as i32;
            }
        }
        st.state_version += 1;
        let sv = st.state_version;

        let mut post_summary = Map::new();
        post_summary.insert("x".into(), json!(st.x));
        post_summary.insert("y".into(), json!(st.y));

        let res = ActResult {
            accepted: true,
            action_handle: handle.clone(),
            state_version: sv,
        };
        st.trace_handles.insert(params.trace_id.clone(), res.clone());

        let completed_steps = params
            .sequence_steps
            .as_ref()
            .map(|s| s.len() as u32)
            .unwrap_or(1);
        let notif = ActionResultNotification {
            session_id: params.session_id,
            action_handle: handle,
            trace_id: params.trace_id,
            status: ActionExecutionStatus::Completed,
            completed_steps,
            failed_step: None,
            causal_trace: CausalTrace {
                pre_state_summary: pre_summary,
                interruption_reason: None,
                post_state_summary: post_summary,
            },
            state_version: sv,
            at: Utc::now(),
        };
        let _ = self.tx.send(JsonRpcNotification::new(
            METHOD_ACTION_RESULT,
            serde_json::to_value(notif).unwrap_or(Value::Null),
        ));

        Ok(res)
    }

    async fn cancel(&self, params: CancelParams) -> Result<CancelResult, JsonRpcError> {
        let mut st = self.inner.lock().await;
        Self::verify_session(&st, &params.session_id)?;
        let Some(active) = st.active_actions.get_mut(&params.action_handle) else {
            return Ok(CancelResult {
                canceled: false,
                action_handle: params.action_handle,
                state_version: st.state_version,
            });
        };
        if !active.interruptible {
            return Err(JsonRpcError::new(
                ERR_ACTION_CONFLICT,
                format!("action {} is not interruptible", active.action_name),
            ));
        }
        let canceled = if let Some(tx) = active.abort_tx.take() {
            tx.send(params.reason).is_ok()
        } else {
            false
        };
        let _ = &active.trace_id;
        Ok(CancelResult {
            canceled,
            action_handle: params.action_handle,
            state_version: st.state_version,
        })
    }

    async fn decision_reply(
        &self,
        params: DecisionReplyParams,
    ) -> Result<DecisionReplyResult, JsonRpcError> {
        let frame = {
            let st = self.inner.lock().await;
            Self::verify_session(&st, &params.session_id)?;
            st.decision_frames
                .get(&params.frame_id)
                .cloned()
                .ok_or_else(|| {
                    JsonRpcError::new(
                        ERR_FRAME_EXPIRED,
                        format!("unknown or expired decision frame: {}", params.frame_id),
                    )
                })?
        };

        let elapsed_ms = (Utc::now() - frame.issued_at).num_milliseconds();
        if elapsed_ms > frame.ttl_ms as i64 {
            return Err(JsonRpcError::new(
                ERR_FRAME_EXPIRED,
                format!(
                    "decision frame {} expired ({elapsed_ms}ms > ttl {}ms)",
                    frame.frame_id, frame.ttl_ms
                ),
            ));
        }

        if !frame.available_atomic_actions.contains(&params.chosen_action)
            && params.chosen_action != "escalate_unknown"
        {
            return Err(JsonRpcError::new(
                ERR_FORBIDDEN_OPCODE,
                format!(
                    "chosen_action {} not in available_atomic_actions",
                    params.chosen_action
                ),
            ));
        }

        let act_res = self
            .act(ActParams {
                session_id: params.session_id,
                trace_id: params.trace_id,
                action_name: params.chosen_action,
                args: Map::new(),
                expected_state_version: Some(params.expected_state_version),
                sequence_steps: params.sequence_steps,
            })
            .await?;

        Ok(DecisionReplyResult {
            accepted: act_res.accepted,
            action_handle: act_res.action_handle,
            state_version: act_res.state_version,
        })
    }

    fn subscribe_notifications(&self) -> broadcast::Receiver<JsonRpcNotification> {
        self.tx.subscribe()
    }
}

/// Dispatches a single JSON-RPC 2.0 request against any `OgapPlugin`.
pub async fn dispatch_rpc_request<P: OgapPlugin>(
    plugin: &P,
    req: JsonRpcRequest,
) -> JsonRpcResponse {
    let id = req.id.clone();
    let res: Result<Value, JsonRpcError> = match req.method.as_str() {
        METHOD_HANDSHAKE => match serde_json::from_value::<HandshakeParams>(req.params) {
            Ok(p) => plugin
                .handshake(p)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
            Err(e) => Err(JsonRpcError::new(
                ERR_INVALID_PARAMS,
                format!("invalid handshake params: {e}"),
            )),
        },
        METHOD_PING => match serde_json::from_value::<PingParams>(req.params) {
            Ok(p) => plugin
                .ping(p)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
            Err(e) => Err(JsonRpcError::new(ERR_INVALID_PARAMS, e.to_string())),
        },
        METHOD_MANIFEST => {
            let sid = req
                .params
                .get("session_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            plugin
                .manifest(sid)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null))
        }
        METHOD_OBSERVE => match serde_json::from_value::<ObserveParams>(req.params) {
            Ok(p) => plugin
                .observe(p)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
            Err(e) => Err(JsonRpcError::new(ERR_INVALID_PARAMS, e.to_string())),
        },
        METHOD_ACT => match serde_json::from_value::<ActParams>(req.params) {
            Ok(p) => plugin
                .act(p)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
            Err(e) => Err(JsonRpcError::new(ERR_INVALID_PARAMS, e.to_string())),
        },
        METHOD_CANCEL => match serde_json::from_value::<CancelParams>(req.params) {
            Ok(p) => plugin
                .cancel(p)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
            Err(e) => Err(JsonRpcError::new(ERR_INVALID_PARAMS, e.to_string())),
        },
        METHOD_DECISION_REPLY => match serde_json::from_value::<DecisionReplyParams>(req.params) {
            Ok(p) => plugin
                .decision_reply(p)
                .await
                .map(|r| serde_json::to_value(r).unwrap_or(Value::Null)),
            Err(e) => Err(JsonRpcError::new(ERR_INVALID_PARAMS, e.to_string())),
        },
        other => Err(JsonRpcError::new(
            ERR_METHOD_NOT_FOUND,
            format!("unknown OGAP method: {other}"),
        )),
    };

    match res {
        Ok(v) => JsonRpcResponse::ok(id, v),
        Err(e) => JsonRpcResponse::err(Some(id), e),
    }
}

/// Spawns a local WebSocket JSON-RPC 2.0 server serving any `OgapPlugin` on the bound address.
pub async fn spawn_plugin_ws_server<P: OgapPlugin + 'static>(
    plugin: Arc<P>,
    bind_addr: SocketAddr,
) -> std::io::Result<(SocketAddr, tokio::task::JoinHandle<()>)> {
    let listener = TcpListener::bind(bind_addr).await?;
    let local_addr = listener.local_addr()?;

    let handle = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let plugin = plugin.clone();
            tokio::spawn(async move {
                let Ok(ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                let (mut sink, mut stream) = ws.split();
                let mut rx = plugin.subscribe_notifications();

                loop {
                    tokio::select! {
                        Ok(notif) = rx.recv() => {
                            if let Ok(txt) = serde_json::to_string(&notif)
                                && sink.send(Message::Text(txt.into())).await.is_err()
                            {
                                break;
                            }
                        }
                        msg = stream.next() => {
                            match msg {
                                Some(Ok(Message::Text(txt))) => {
                                    let resp = match JsonRpcMessage::parse_str(&txt) {
                                        Ok(JsonRpcMessage::Request(req)) => {
                                            dispatch_rpc_request(plugin.as_ref(), req).await
                                        }
                                        Ok(_) => continue,
                                        Err(e) => JsonRpcResponse::err(
                                            None,
                                            JsonRpcError::new(ERR_PARSE_ERROR, e.to_string()),
                                        ),
                                    };
                                    if let Ok(out) = serde_json::to_string(&resp)
                                        && sink.send(Message::Text(out.into())).await.is_err()
                                    {
                                        break;
                                    }
                                }
                                Some(Ok(Message::Ping(p))) => {
                                    let _ = sink.send(Message::Pong(p)).await;
                                }
                                Some(Ok(Message::Close(_))) | None => break,
                                _ => {}
                            }
                        }
                    }
                }
            });
        }
    });

    Ok((local_addr, handle))
}
