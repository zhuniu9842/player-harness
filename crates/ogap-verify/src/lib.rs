//! OGAP v0.2 WebSocket Conformance Verifier library.

use std::sync::Arc;
use std::time::Duration;

use chrono::{Duration as ChronoDuration, Utc};
use futures_util::{SinkExt, StreamExt};
use ogap_protocol::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckOutcome {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationReport {
    pub target: String,
    pub protocol_ver: String,
    pub passed_count: usize,
    pub total_count: usize,
    pub all_passed: bool,
    pub checks: Vec<CheckOutcome>,
}

struct WsRpcClient {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next_id: i64,
    buffered_notifs: Vec<JsonRpcNotification>,
}

impl WsRpcClient {
    async fn connect(url: &str) -> Result<Self, String> {
        let (ws, _) = tokio_tungstenite::connect_async(url)
            .await
            .map_err(|e| format!("ws connect failed: {e}"))?;
        Ok(Self {
            ws,
            next_id: 1,
            buffered_notifs: Vec::new(),
        })
    }

    async fn call_raw(&mut self, method: &str, params: Value) -> Result<JsonRpcResponse, String> {
        let id = RpcId::Number(self.next_id);
        self.next_id += 1;
        let req = JsonRpcRequest::new(id.clone(), method, params);
        let txt = serde_json::to_string(&req).map_err(|e| e.to_string())?;
        self.ws
            .send(Message::Text(txt.into()))
            .await
            .map_err(|e| format!("ws send failed: {e}"))?;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!("timeout waiting for response to {method}"));
            }
            let frame = tokio::time::timeout(remaining, self.ws.next())
                .await
                .map_err(|_| format!("timeout waiting for response to {method}"))?
                .ok_or_else(|| "websocket closed unexpectedly".to_string())?
                .map_err(|e| format!("ws read error: {e}"))?;

            if let Message::Text(s) = frame {
                match JsonRpcMessage::parse_str(&s) {
                    Ok(JsonRpcMessage::Response(resp)) if resp.id.as_ref() == Some(&id) => {
                        return Ok(resp);
                    }
                    Ok(JsonRpcMessage::Notification(n)) => {
                        self.buffered_notifs.push(n);
                    }
                    Ok(_) => {}
                    Err(e) => return Err(format!("invalid json-rpc 2.0 frame from plugin: {e}")),
                }
            }
        }
    }

    async fn wait_notification(
        &mut self,
        method: &str,
        timeout_ms: u64,
    ) -> Result<JsonRpcNotification, String> {
        if let Some(pos) = self
            .buffered_notifs
            .iter()
            .position(|n| n.method == method)
        {
            return Ok(self.buffered_notifs.remove(pos));
        }
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!("timeout waiting for notification {method}"));
            }
            let frame = tokio::time::timeout(remaining, self.ws.next())
                .await
                .map_err(|_| format!("timeout waiting for notification {method}"))?
                .ok_or_else(|| "websocket closed unexpectedly".to_string())?
                .map_err(|e| format!("ws read error: {e}"))?;

            if let Message::Text(s) = frame
                && let Ok(JsonRpcMessage::Notification(n)) = JsonRpcMessage::parse_str(&s)
            {
                if n.method == method {
                    return Ok(n);
                }
                self.buffered_notifs.push(n);
            }
        }
    }
}

/// Runs the full OGAP v0.2 conformance suite against a WebSocket plugin endpoint.
/// When `mock_hook` is provided (self-test mode), also triggers decision frames to verify
/// `FRAME_EXPIRED` and `ogap/decision_reply` handles end-to-end.
pub async fn verify_ws_endpoint(
    url: &str,
    account_id: &str,
    secret: &str,
    mock_hook: Option<Arc<MockOgapPlugin>>,
) -> VerificationReport {
    let mut checks = Vec::new();
    let mut client = match WsRpcClient::connect(url).await {
        Ok(c) => c,
        Err(e) => {
            checks.push(CheckOutcome {
                name: "ws_connect".into(),
                passed: false,
                detail: e,
            });
            return build_report(url, checks);
        }
    };

    // 1. Handshake MUST reject unknown/admin fields closed
    let bad_hs = client
        .call_raw(
            METHOD_HANDSHAKE,
            json!({
                "protocol_ver": OGAP_PROTOCOL_VERSION,
                "auth": {
                    "kind": "player_credentials",
                    "account_id": account_id,
                    "secret": secret,
                    "gm_token": "forbidden_admin_secret"
                }
            }),
        )
        .await;
    match bad_hs {
        Ok(resp) if resp.error.is_some() => {
            let err = resp.error.unwrap();
            let ok = err.code == ERR_INVALID_PARAMS || err.code == ERR_AUTH_FAILED;
            checks.push(CheckOutcome {
                name: "handshake_rejects_admin_fields".into(),
                passed: ok,
                detail: format!("rejected with code {}: {}", err.code, err.message),
            });
        }
        Ok(_) => checks.push(CheckOutcome {
            name: "handshake_rejects_admin_fields".into(),
            passed: false,
            detail: "plugin accepted forbidden gm_token field in handshake!".into(),
        }),
        Err(e) => checks.push(CheckOutcome {
            name: "handshake_rejects_admin_fields".into(),
            passed: false,
            detail: e,
        }),
    }

    // 2. Valid handshake & GameManifest schema/parity validation
    let hs_resp = client
        .call_raw(
            METHOD_HANDSHAKE,
            json!({
                "protocol_ver": OGAP_PROTOCOL_VERSION,
                "auth": {
                    "kind": "player_credentials",
                    "account_id": account_id,
                    "secret": secret
                }
            }),
        )
        .await;
    let hs: HandshakeResult = match hs_resp {
        Ok(resp) => match resp.result.and_then(|v| serde_json::from_value(v).ok()) {
            Some(h) => h,
            None => {
                checks.push(CheckOutcome {
                    name: "handshake_and_manifest_valid".into(),
                    passed: false,
                    detail: format!("handshake failed or invalid result: {:?}", resp.error),
                });
                return build_report(url, checks);
            }
        },
        Err(e) => {
            checks.push(CheckOutcome {
                name: "handshake_and_manifest_valid".into(),
                passed: false,
                detail: e,
            });
            return build_report(url, checks);
        }
    };

    let manifest_ok = is_compatible_protocol_version(&hs.protocol_ver)
        && hs.manifest.validate().is_ok();
    checks.push(CheckOutcome {
        name: "handshake_and_manifest_valid".into(),
        passed: manifest_ok,
        detail: match hs.manifest.validate() {
            Ok(()) => format!(
                "game_id={} ver={} actions={} channels={} parity={:?}",
                hs.manifest.game_id,
                hs.protocol_ver,
                hs.manifest.actions.len(),
                hs.manifest.observation_channels.len(),
                hs.manifest.parity_declaration.tier
            ),
            Err(e) => format!("manifest validation error: {e}"),
        },
    });

    let sid = hs.session_id.clone();

    // 3. Keepalive ping/pong
    let ping_res = client
        .call_raw(
            METHOD_PING,
            json!({ "session_id": sid, "client_time": Utc::now() }),
        )
        .await;
    checks.push(match ping_res {
        Ok(r) if r.error.is_none() && r.result.is_some() => CheckOutcome {
            name: "ping_pong_keepalive".into(),
            passed: true,
            detail: "ogap/ping returned valid pong".into(),
        },
        Ok(r) => CheckOutcome {
            name: "ping_pong_keepalive".into(),
            passed: false,
            detail: format!("ping error: {:?}", r.error),
        },
        Err(e) => CheckOutcome {
            name: "ping_pong_keepalive".into(),
            passed: false,
            detail: e,
        },
    });

    // 4. Observe taint separation
    let obs_res = client
        .call_raw(METHOD_OBSERVE, json!({ "session_id": sid }))
        .await;
    let current_sv = match obs_res {
        Ok(r) => match r.result.and_then(|v| serde_json::from_value::<ObserveResult>(v).ok()) {
            Some(obs) => {
                let has_trusted = !obs.trusted_meta.is_empty();
                checks.push(CheckOutcome {
                    name: "observe_taint_separation".into(),
                    passed: has_trusted,
                    detail: format!(
                        "channel={} state_version={} trusted_keys={} untrusted_keys={}",
                        obs.channel,
                        obs.state_version,
                        obs.trusted_meta.len(),
                        obs.untrusted_fields.len()
                    ),
                });
                obs.state_version
            }
            None => {
                checks.push(CheckOutcome {
                    name: "observe_taint_separation".into(),
                    passed: false,
                    detail: format!("invalid ObserveResult: {:?}", r.error),
                });
                hs.state_version
            }
        },
        Err(e) => {
            checks.push(CheckOutcome {
                name: "observe_taint_separation".into(),
                passed: false,
                detail: e,
            });
            hs.state_version
        }
    };

    // Pick first normal action for idempotency / CAS checks
    let sample_action = hs
        .manifest
        .actions
        .iter()
        .find(|a| a.risk_tier == RiskTier::Normal && a.name != "channel_cast")
        .or_else(|| hs.manifest.actions.first())
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "move_to".into());

    // 5. Idempotent trace_id
    let idem_trace = format!("verify_idem_{}", uuid::Uuid::new_v4().simple());
    let act1 = client
        .call_raw(
            METHOD_ACT,
            json!({
                "session_id": sid,
                "trace_id": idem_trace,
                "action_name": sample_action,
                "args": { "x": 110, "y": 210 }
            }),
        )
        .await;
    let act2 = client
        .call_raw(
            METHOD_ACT,
            json!({
                "session_id": sid,
                "trace_id": idem_trace,
                "action_name": sample_action,
                "args": { "x": 110, "y": 210 }
            }),
        )
        .await;
    let latest_sv = match (act1, act2) {
        (Ok(r1), Ok(r2)) => {
            let a1 = r1.result.and_then(|v| serde_json::from_value::<ActResult>(v).ok());
            let a2 = r2.result.and_then(|v| serde_json::from_value::<ActResult>(v).ok());
            match (a1, a2) {
                (Some(a1), Some(a2)) => {
                    let same = a1.action_handle == a2.action_handle && a1.state_version == a2.state_version;
                    checks.push(CheckOutcome {
                        name: "act_idempotent_trace_id".into(),
                        passed: same,
                        detail: format!(
                            "handle1={} handle2={} sv={}",
                            a1.action_handle, a2.action_handle, a1.state_version
                        ),
                    });
                    a1.state_version
                }
                _ => {
                    checks.push(CheckOutcome {
                        name: "act_idempotent_trace_id".into(),
                        passed: false,
                        detail: "failed to parse ActResult".into(),
                    });
                    current_sv
                }
            }
        }
        _ => {
            checks.push(CheckOutcome {
                name: "act_idempotent_trace_id".into(),
                passed: false,
                detail: "RPC error during idempotency check".into(),
            });
            current_sv
        }
    };

    // 6. CAS state_version mismatch -> -32003
    let cas_resp = client
        .call_raw(
            METHOD_ACT,
            json!({
                "session_id": sid,
                "trace_id": format!("verify_cas_{}", uuid::Uuid::new_v4().simple()),
                "action_name": sample_action,
                "args": { "x": 120, "y": 220 },
                "expected_state_version": latest_sv + 999
            }),
        )
        .await;
    checks.push(match cas_resp {
        Ok(r) if r.error.as_ref().map(|e| e.code) == Some(ERR_STATE_VERSION_MISMATCH) => CheckOutcome {
            name: "act_state_version_cas_mismatch".into(),
            passed: true,
            detail: "rejected stale expected_state_version with -32003".into(),
        },
        Ok(r) => CheckOutcome {
            name: "act_state_version_cas_mismatch".into(),
            passed: false,
            detail: format!("expected -32003, got: {:?}", r),
        },
        Err(e) => CheckOutcome {
            name: "act_state_version_cas_mismatch".into(),
            passed: false,
            detail: e,
        },
    });

    // 7. Forbidden/undeclared action -> -32007
    let forbid_resp = client
        .call_raw(
            METHOD_ACT,
            json!({
                "session_id": sid,
                "trace_id": format!("verify_forbid_{}", uuid::Uuid::new_v4().simple()),
                "action_name": "gm_debug_instant_kill",
                "args": {}
            }),
        )
        .await;
    checks.push(match forbid_resp {
        Ok(r) if r.error.as_ref().map(|e| e.code) == Some(ERR_FORBIDDEN_OPCODE) => CheckOutcome {
            name: "act_forbidden_action_rejected".into(),
            passed: true,
            detail: "rejected undeclared gm_debug_instant_kill with -32007".into(),
        },
        Ok(r) => CheckOutcome {
            name: "act_forbidden_action_rejected".into(),
            passed: false,
            detail: format!("expected -32007, got: {:?}", r),
        },
        Err(e) => CheckOutcome {
            name: "act_forbidden_action_rejected".into(),
            passed: false,
            detail: e,
        },
    });

    // 8. Interruptible action + ogap/cancel -> ActionResultNotification(interrupted)
    if let Some(inter) = hs.manifest.actions.iter().find(|a| a.name == "channel_cast" && a.interruptible) {
        let trace_c = format!("verify_cancel_{}", uuid::Uuid::new_v4().simple());
        let start = client
            .call_raw(
                METHOD_ACT,
                json!({
                    "session_id": sid,
                    "trace_id": trace_c,
                    "action_name": inter.name,
                    "args": { "duration_ms": 2000 }
                }),
            )
            .await;
        if let Ok(r) = start
            && let Some(act_res) = r.result.and_then(|v| serde_json::from_value::<ActResult>(v).ok())
        {
            let cancel_res = client
                .call_raw(
                    METHOD_CANCEL,
                    json!({
                        "session_id": sid,
                        "action_handle": act_res.action_handle,
                        "reason": "slow_brain_override"
                    }),
                )
                .await;
            let cancel_ok = matches!(
                cancel_res,
                Ok(cr) if cr.result.clone().and_then(|v| serde_json::from_value::<CancelResult>(v).ok()).map(|c| c.canceled).unwrap_or(false)
            );
            let mut got_interrupted = false;
            for _ in 0..5 {
                if let Ok(n) = client.wait_notification(METHOD_ACTION_RESULT, 1500).await
                    && let Ok(ar) = serde_json::from_value::<ActionResultNotification>(n.params)
                    && ar.action_handle == act_res.action_handle
                {
                    got_interrupted = ar.status == ActionExecutionStatus::Interrupted;
                    break;
                }
            }
            checks.push(CheckOutcome {
                name: "act_cancel_preemption".into(),
                passed: cancel_ok && got_interrupted,
                detail: format!(
                    "cancel_ok={cancel_ok} interrupted_notification={got_interrupted}"
                ),
            });
        }
    }

    // 9 & 10. DecisionFrame expired drop (-32006) & valid decision_reply handle
    if let Some(mock) = mock_hook {
        if let Ok(exp_frame) = mock
            .emit_decision_frame(100, Utc::now() - ChronoDuration::seconds(2))
            .await
        {
            let exp_resp = client
                .call_raw(
                    METHOD_DECISION_REPLY,
                    json!({
                        "session_id": sid,
                        "frame_id": exp_frame.frame_id,
                        "trace_id": "verify_exp_reply",
                        "expected_state_version": exp_frame.state_version,
                        "chosen_action": "move_to",
                        "confidence": 0.85
                    }),
                )
                .await;
            checks.push(match exp_resp {
                Ok(r) if r.error.as_ref().map(|e| e.code) == Some(ERR_FRAME_EXPIRED) => CheckOutcome {
                    name: "decision_reply_expired_frame_rejected".into(),
                    passed: true,
                    detail: "expired decision frame rejected with -32006 FRAME_EXPIRED".into(),
                },
                Ok(r) => CheckOutcome {
                    name: "decision_reply_expired_frame_rejected".into(),
                    passed: false,
                    detail: format!("expected -32006, got: {:?}", r),
                },
                Err(e) => CheckOutcome {
                    name: "decision_reply_expired_frame_rejected".into(),
                    passed: false,
                    detail: e,
                },
            });
        }

        if let Ok(fresh_frame) = mock.emit_decision_frame(2000, Utc::now()).await {
            let reply_resp = client
                .call_raw(
                    METHOD_DECISION_REPLY,
                    json!({
                        "session_id": sid,
                        "frame_id": fresh_frame.frame_id,
                        "trace_id": "verify_fresh_reply",
                        "expected_state_version": fresh_frame.state_version,
                        "chosen_action": "move_to",
                        "sequence_steps": [
                            { "action_name": "move_to", "args": Map::<String, Value>::new(), "abort_on_event": ["stun"] }
                        ],
                        "confidence": 0.92
                    }),
                )
                .await;
            checks.push(match reply_resp {
                Ok(r) => match r.result.clone().and_then(|v| serde_json::from_value::<DecisionReplyResult>(v).ok()) {
                    Some(dr) if dr.accepted && !dr.action_handle.is_empty() => CheckOutcome {
                        name: "decision_reply_valid_returns_handle".into(),
                        passed: true,
                        detail: format!("accepted=true handle={} sv={}", dr.action_handle, dr.state_version),
                    },
                    _ => CheckOutcome {
                        name: "decision_reply_valid_returns_handle".into(),
                        passed: false,
                        detail: format!("unexpected reply response: {:?}", r),
                    },
                },
                Err(e) => CheckOutcome {
                    name: "decision_reply_valid_returns_handle".into(),
                    passed: false,
                    detail: e,
                },
            });
        }
    }

    build_report(url, checks)
}

fn build_report(target: &str, checks: Vec<CheckOutcome>) -> VerificationReport {
    let passed_count = checks.iter().filter(|c| c.passed).count();
    let total_count = checks.len();
    VerificationReport {
        target: target.to_string(),
        protocol_ver: OGAP_PROTOCOL_VERSION.into(),
        passed_count,
        total_count,
        all_passed: passed_count == total_count && total_count > 0,
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    #[tokio::test]
    async fn self_test_against_mock_plugin_passes_all_checks() {
        let plugin = Arc::new(MockOgapPlugin::new());
        let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let (local_addr, srv) = spawn_plugin_ws_server(plugin.clone(), addr).await.unwrap();
        let url = format!("ws://{local_addr}");
        let report = verify_ws_endpoint(&url, "verify_player", "verify_secret", Some(plugin)).await;
        srv.abort();
        for c in &report.checks {
            assert!(c.passed, "check {} failed: {}", c.name, c.detail);
        }
        assert!(report.all_passed);
        assert_eq!(report.total_count, 10);
    }
}
