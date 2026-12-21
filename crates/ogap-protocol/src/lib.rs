//! Open Game Agent Protocol (OGAP) v0.2 wire types and reference mock plugin.

pub mod client;
pub mod mock;
pub mod rpc;
pub mod types;

pub use client::WsOgapPluginClient;
pub use mock::{MockOgapPlugin, OgapPlugin, dispatch_rpc_request, spawn_plugin_ws_server};
pub use rpc::*;
pub use types::*;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use serde_json::json;

    #[test]
    fn handshake_rejects_unknown_admin_fields() {
        let raw = json!({
            "protocol_ver": "0.2.0",
            "auth": {
                "kind": "player_credentials",
                "account_id": "p1",
                "secret": "s1",
                "is_gm": true
            }
        });
        assert!(serde_json::from_value::<HandshakeParams>(raw).is_err());
    }

    #[test]
    fn mock_manifest_passes_strict_validation() {
        let plugin = MockOgapPlugin::new();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let res = rt
            .block_on(plugin.handshake(HandshakeParams {
                protocol_ver: "0.2.0".into(),
                auth: PlayerAuth {
                    kind: PlayerAuthKind::PlayerCredentials,
                    account_id: "ai_01".into(),
                    secret: "token_01".into(),
                },
                resume_session_id: None,
                last_acked_seq: None,
            }))
            .unwrap();
        assert!(res.manifest.validate().is_ok());
    }

    #[tokio::test]
    async fn expired_decision_frame_returns_frame_expired() {
        let plugin = MockOgapPlugin::new();
        let hs = plugin
            .handshake(HandshakeParams {
                protocol_ver: "0.2.0".into(),
                auth: PlayerAuth {
                    kind: PlayerAuthKind::PlayerToken,
                    account_id: "ai_01".into(),
                    secret: "tok".into(),
                },
                resume_session_id: None,
                last_acked_seq: None,
            })
            .await
            .unwrap();

        let expired = plugin
            .emit_decision_frame(100, Utc::now() - Duration::seconds(2))
            .await
            .unwrap();

        let err = plugin
            .decision_reply(DecisionReplyParams {
                session_id: hs.session_id,
                frame_id: expired.frame_id,
                trace_id: "tr_exp".into(),
                expected_state_version: expired.state_version,
                chosen_action: "move_to".into(),
                sequence_steps: None,
                confidence: 0.9,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, ERR_FRAME_EXPIRED);
    }
}
