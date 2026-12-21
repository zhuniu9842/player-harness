//! Strict JSON-RPC 2.0 envelopes, OGAP v0.2 method names, and standard error codes.

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const OGAP_PROTOCOL_VERSION: &str = "0.2.0";
pub const JSONRPC_VERSION: &str = "2.0";

// Core OGAP v0.2 methods
pub const METHOD_HANDSHAKE: &str = "ogap/handshake";
pub const METHOD_PING: &str = "ogap/ping";
pub const METHOD_MANIFEST: &str = "ogap/manifest";
pub const METHOD_MANIFEST_CHANGED: &str = "ogap/manifest_changed";
pub const METHOD_OBSERVE: &str = "ogap/observe";
pub const METHOD_EVENT: &str = "ogap/event";
pub const METHOD_ACT: &str = "ogap/act";
pub const METHOD_CANCEL: &str = "ogap/cancel";
pub const METHOD_ACTION_RESULT: &str = "ogap/action_result";
pub const METHOD_DECISION_FRAME: &str = "ogap/decision_frame";
pub const METHOD_DECISION_REPLY: &str = "ogap/decision_reply";

// Standard JSON-RPC 2.0 error codes
pub const ERR_PARSE_ERROR: i32 = -32700;
pub const ERR_INVALID_REQUEST: i32 = -32600;
pub const ERR_METHOD_NOT_FOUND: i32 = -32601;
pub const ERR_INVALID_PARAMS: i32 = -32602;
pub const ERR_INTERNAL_ERROR: i32 = -32603;

// Standard OGAP v0.2 error codes (spec/PROTOCOL.md §1)
pub const ERR_AUTH_FAILED: i32 = -32001;
pub const ERR_SESSION_EXPIRED: i32 = -32002;
pub const ERR_STATE_VERSION_MISMATCH: i32 = -32003;
pub const ERR_RATE_LIMITED: i32 = -32004;
pub const ERR_ACTION_CONFLICT: i32 = -32005;
pub const ERR_FRAME_EXPIRED: i32 = -32006;
pub const ERR_FORBIDDEN_OPCODE: i32 = -32007;
pub const ERR_MODAL_LOCK_CONFLICT: i32 = -32008;
pub const ERR_RISK_CAP_EXCEEDED: i32 = -32009;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RpcId {
    Number(i64),
    String(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }

    pub fn with_data(code: i32, message: impl Into<String>, data: Value) -> Self {
        Self {
            code,
            message: message.into(),
            data: Some(data),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: RpcId,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl JsonRpcRequest {
    pub fn new(id: RpcId, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl JsonRpcNotification {
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Option<RpcId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    pub fn ok(id: RpcId, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id: Some(id),
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: Option<RpcId>, error: JsonRpcError) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            result: None,
            error: Some(error),
        }
    }
}

#[derive(Debug, Clone)]
pub enum JsonRpcMessage {
    Request(JsonRpcRequest),
    Notification(JsonRpcNotification),
    Response(JsonRpcResponse),
}

#[derive(Debug, thiserror::Error)]
pub enum WireParseError {
    #[error("invalid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("missing or invalid jsonrpc version (expected \"2.0\")")]
    InvalidVersion,
    #[error("invalid JSON-RPC 2.0 envelope")]
    InvalidEnvelope,
}

impl JsonRpcMessage {
    /// Parses and strictly validates a JSON-RPC 2.0 message frame (stripping leading UTF-8 BOM).
    pub fn parse_str(raw: &str) -> Result<Self, WireParseError> {
        let clean = raw.trim_start_matches('\u{feff}').trim();
        let val: Value = serde_json::from_str(clean)?;
        let obj = val.as_object().ok_or(WireParseError::InvalidEnvelope)?;
        if obj.get("jsonrpc").and_then(Value::as_str) != Some(JSONRPC_VERSION) {
            return Err(WireParseError::InvalidVersion);
        }
        if obj.contains_key("method") {
            if obj.contains_key("id") && !obj["id"].is_null() {
                Ok(Self::Request(serde_json::from_value(val)?))
            } else {
                Ok(Self::Notification(serde_json::from_value(val)?))
            }
        } else if obj.contains_key("result") || obj.contains_key("error") {
            Ok(Self::Response(serde_json::from_value(val)?))
        } else {
            Err(WireParseError::InvalidEnvelope)
        }
    }
}

/// Checks OGAP SemVer compatibility: same major (0.2.x requires major=0, minor=2).
pub fn is_compatible_protocol_version(ver: &str) -> bool {
    let mut parts = ver.split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok());
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok());
    let patch = parts.next().and_then(|s| s.parse::<u32>().ok());
    matches!((major, minor, patch), (Some(0), Some(2), Some(_)))
}
