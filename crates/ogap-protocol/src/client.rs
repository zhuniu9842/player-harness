//! Remote WebSocket JSON-RPC 2.0 client implementing `OgapPlugin`.
//! Allows `SessionRuntime` / `harness-gateway` to connect to any out-of-process
//! community or first-party OGAP v0.2 game plugin over `ws://` or `wss://`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

use crate::mock::OgapPlugin;
use crate::rpc::*;
use crate::types::*;

pub struct WsOgapPluginClient {
    out_tx: mpsc::Sender<String>,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<JsonRpcResponse>>>>,
    notifs_tx: broadcast::Sender<JsonRpcNotification>,
    next_id: AtomicI64,
    timeout: Duration,
}

impl WsOgapPluginClient {
    pub async fn connect(url: &str) -> Result<Arc<Self>, JsonRpcError> {
        let (ws, _) = tokio_tungstenite::connect_async(url).await.map_err(|e| {
            JsonRpcError::new(ERR_INTERNAL_ERROR, format!("ws connect `{url}` failed: {e}"))
        })?;
        let (mut sink, mut stream) = ws.split();
        let (out_tx, mut out_rx) = mpsc::channel::<String>(64);
        let pending: Arc<Mutex<HashMap<i64, oneshot::Sender<JsonRpcResponse>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (notifs_tx, _) = broadcast::channel(128);

        let pending_reader = pending.clone();
        let notifs_reader = notifs_tx.clone();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    Some(txt) = out_rx.recv() => {
                        if sink.send(Message::Text(txt.into())).await.is_err() {
                            break;
                        }
                    }
                    incoming = stream.next() => {
                        match incoming {
                            Some(Ok(Message::Text(txt))) => {
                                match JsonRpcMessage::parse_str(&txt) {
                                    Ok(JsonRpcMessage::Response(resp)) => {
                                        if let Some(RpcId::Number(id)) = resp.id
                                            && let Some(tx) = pending_reader.lock().await.remove(&id)
                                        {
                                            let _ = tx.send(resp);
                                        }
                                    }
                                    Ok(JsonRpcMessage::Notification(n)) => {
                                        let _ = notifs_reader.send(n);
                                    }
                                    _ => {}
                                }
                            }
                            Some(Ok(Message::Close(_))) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        });

        Ok(Arc::new(Self {
            out_tx,
            pending,
            notifs_tx,
            next_id: AtomicI64::new(1),
            timeout: Duration::from_secs(10),
        }))
    }

    async fn call<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> Result<T, JsonRpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = JsonRpcRequest::new(RpcId::Number(id), method, params);
        let raw = serde_json::to_string(&req)
            .map_err(|e| JsonRpcError::new(ERR_INTERNAL_ERROR, e.to_string()))?;

        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        if self.out_tx.send(raw).await.is_err() {
            self.pending.lock().await.remove(&id);
            return Err(JsonRpcError::new(
                ERR_SESSION_EXPIRED,
                "plugin websocket closed",
            ));
        }

        let resp = tokio::time::timeout(self.timeout, rx)
            .await
            .map_err(|_| JsonRpcError::new(ERR_INTERNAL_ERROR, format!("rpc timeout: {method}")))?
            .map_err(|_| JsonRpcError::new(ERR_SESSION_EXPIRED, "plugin disconnected"))?;

        if let Some(err) = resp.error {
            return Err(err);
        }
        let val = resp.result.unwrap_or(Value::Null);
        serde_json::from_value(val).map_err(|e| {
            JsonRpcError::new(
                ERR_INTERNAL_ERROR,
                format!("invalid response payload for {method}: {e}"),
            )
        })
    }
}

#[async_trait]
impl OgapPlugin for WsOgapPluginClient {
    async fn handshake(&self, params: HandshakeParams) -> Result<HandshakeResult, JsonRpcError> {
        self.call(METHOD_HANDSHAKE, serde_json::to_value(params).unwrap_or(Value::Null))
            .await
    }

    async fn ping(&self, params: PingParams) -> Result<PongResult, JsonRpcError> {
        self.call(METHOD_PING, serde_json::to_value(params).unwrap_or(Value::Null))
            .await
    }

    async fn manifest(&self, session_id: &str) -> Result<GameManifest, JsonRpcError> {
        self.call(METHOD_MANIFEST, json!({ "session_id": session_id }))
            .await
    }

    async fn observe(&self, params: ObserveParams) -> Result<ObserveResult, JsonRpcError> {
        self.call(METHOD_OBSERVE, serde_json::to_value(params).unwrap_or(Value::Null))
            .await
    }

    async fn act(&self, params: ActParams) -> Result<ActResult, JsonRpcError> {
        self.call(METHOD_ACT, serde_json::to_value(params).unwrap_or(Value::Null))
            .await
    }

    async fn cancel(&self, params: CancelParams) -> Result<CancelResult, JsonRpcError> {
        self.call(METHOD_CANCEL, serde_json::to_value(params).unwrap_or(Value::Null))
            .await
    }

    async fn decision_reply(
        &self,
        params: DecisionReplyParams,
    ) -> Result<DecisionReplyResult, JsonRpcError> {
        self.call(
            METHOD_DECISION_REPLY,
            serde_json::to_value(params).unwrap_or(Value::Null),
        )
        .await
    }

    fn subscribe_notifications(&self) -> broadcast::Receiver<JsonRpcNotification> {
        self.notifs_tx.subscribe()
    }
}
