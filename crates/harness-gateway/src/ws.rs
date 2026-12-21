use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::Utc;
use harness_core::ogap::{DecisionFrame, ObserveParams};
use harness_core::{
    CandidateKind, ChannelKind, ChannelsConfig, DecisionBrainProvider, DecisionCandidate,
    DecisionQuery, ESCALATE_UNKNOWN_CANDIDATE, InboundChatMessage, InboundParseResult,
    MultiChannelRouter, SessionRuntime, SlowBrainRequest, parse_inbound_payload,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::RwLock;
use uuid::Uuid;

const FALLBACK_HTML: &str = include_str!("ui.html");

#[derive(Clone)]
pub struct HttpState {
    pub session: Arc<SessionRuntime>,
    pub channels: Arc<MultiChannelRouter>,
    pub channels_config_path: PathBuf,
    pub player_config_path: Option<PathBuf>,
    pub telemetry_log_path: Option<PathBuf>,
    pub web_dist_dir: PathBuf,
    pub live_decision_brain: Arc<RwLock<Arc<dyn DecisionBrainProvider>>>,
}

#[derive(Deserialize)]
pub struct ActBody {
    pub action_name: String,
    #[serde(default)]
    pub args: Map<String, Value>,
    #[serde(default)]
    pub trace_id: Option<String>,
    #[serde(default)]
    pub expected_state_version: Option<u64>,
}

#[derive(Deserialize)]
pub struct MemoryQuery {
    #[serde(default)]
    pub q: String,
}

#[derive(Deserialize)]
pub struct ReplayQuery {
    #[serde(default = "default_replay_limit")]
    pub limit: usize,
}

fn default_replay_limit() -> usize {
    200
}

#[derive(Deserialize)]
pub struct ChatMessagesQuery {
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default = "default_chat_limit")]
    pub limit: usize,
}

fn default_chat_limit() -> usize {
    100
}

#[derive(Deserialize)]
pub struct ChatSendBody {
    #[serde(default = "default_web_dm")]
    pub channel: String,
    #[serde(default = "default_peer_id")]
    pub peer_id: String,
    #[serde(default = "default_peer_name")]
    pub peer_name: String,
    pub text: String,
    #[serde(default)]
    pub reply_target: Option<String>,
}

fn default_web_dm() -> String {
    "web_dm".into()
}
fn default_peer_id() -> String {
    "owner".into()
}
fn default_peer_name() -> String {
    "Human Player".into()
}

#[derive(Deserialize)]
pub struct CreateCommitmentBody {
    #[serde(default)]
    pub game_id: String,
    pub with_who: String,
    pub summary: String,
    #[serde(default)]
    pub due_at: Option<String>,
}

#[derive(Deserialize)]
pub struct TestChannelBody {
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
}

pub fn router(state: HttpState) -> Router {
    Router::new()
        .route("/", get(console_index))
        .route("/assets/{*path}", get(serve_static_asset))
        .route("/health", get(health))
        .route("/api/v1/manifest", get(manifest))
        .route("/api/v1/observe", get(observe))
        .route("/api/v1/act", post(execute_action))
        .route("/api/v1/observer/memories", get(observer_memories))
        .route("/api/v1/observer/playbooks", get(observer_playbooks))
        .route("/api/v1/observer/social", get(observer_social))
        .route("/api/v1/observer/replay", get(observer_replay))
        .route(
            "/api/v1/config/player",
            get(get_player_config).put(put_player_config),
        )
        .route("/api/v1/config/test-brains", post(test_brains))
        .route("/api/v1/channels", get(get_channels).put(put_channels))
        .route("/api/v1/channels/test/{kind}", post(test_channel))
        .route("/api/v1/channels/inbound/{kind}", post(inbound_channel))
        .route("/api/v1/chat/messages", get(list_chat_messages))
        .route("/api/v1/chat/send", post(send_chat_message))
        .route("/api/v1/commitments", post(create_commitment))
        .route("/api/v1/commitments/{id}", delete(delete_commitment))
        .route("/ws/telemetry", get(ws_telemetry_readonly))
        .fallback(get(console_index))
        .with_state(state)
}

async fn console_index(State(st): State<HttpState>) -> Response {
    let idx = st.web_dist_dir.join("index.html");
    if let Ok(html) = std::fs::read_to_string(&idx) {
        return Html(html).into_response();
    }
    Html(FALLBACK_HTML).into_response()
}

async fn serve_static_asset(
    State(st): State<HttpState>,
    AxumPath(rel): AxumPath<String>,
) -> Response {
    // Reject path traversal
    if rel.contains("..") || rel.starts_with('/') || rel.starts_with('\\') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let full = st.web_dist_dir.join("assets").join(&rel);
    match std::fs::read(&full) {
        Ok(bytes) => {
            let mime = guess_mime(&full);
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, mime)
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(Body::from(bytes))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

fn guess_mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "woff2" => "font/woff2",
        "json" => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    }
}

async fn health(State(st): State<HttpState>) -> impl IntoResponse {
    let lease = st.session.lease_state().await;
    let channels_cfg = st.channels.get_config();
    let enabled_channels = channels_cfg.channels.iter().filter(|c| c.enabled).count();
    let (memory_count, commitment_count, chat_count) = st
        .session
        .player
        .memory
        .lock()
        .map(|m| {
            (
                m.list_recent_memories(500).map(|v| v.len()).unwrap_or(0),
                m.list_open_commitments().map(|v| v.len()).unwrap_or(0),
                m.list_chat_messages(None, 500)
                    .map(|v| v.len())
                    .unwrap_or(0),
            )
        })
        .unwrap_or((0, 0, 0));

    Json(json!({
        "ok": true,
        "game_id": st.session.manifest.game_id,
        "session_id": st.session.session_id,
        "player_id": st.session.player.player_id,
        "lease_state": lease,
        "enabled_channels": enabled_channels,
        "total_channels": channels_cfg.channels.len(),
        "memory_count": memory_count,
        "open_commitments": commitment_count,
        "chat_messages": chat_count,
        "web_ui_built": st.web_dist_dir.join("index.html").exists(),
    }))
}

async fn manifest(State(st): State<HttpState>) -> impl IntoResponse {
    Json(json!(st.session.manifest))
}

async fn observe(State(st): State<HttpState>) -> impl IntoResponse {
    match st
        .session
        .plugin
        .observe(ObserveParams {
            session_id: st.session.session_id.clone(),
            channel: None,
        })
        .await
    {
        Ok(obs) => (StatusCode::OK, Json(json!(obs))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "code": e.code, "error": e.message })),
        )
            .into_response(),
    }
}

async fn execute_action(
    State(st): State<HttpState>,
    Json(body): Json<ActBody>,
) -> impl IntoResponse {
    let trace_id = body
        .trace_id
        .unwrap_or_else(|| format!("http_{}", Uuid::new_v4().simple()));
    match st
        .session
        .execute_slow_action(
            trace_id,
            body.action_name,
            body.args,
            body.expected_state_version,
        )
        .await
    {
        Ok(res) => (StatusCode::OK, Json(json!(res))).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn observer_memories(
    State(st): State<HttpState>,
    Query(q): Query<MemoryQuery>,
) -> impl IntoResponse {
    let Ok(mem) = st.session.player.memory.lock() else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "memory lock poisoned" })),
        )
            .into_response();
    };
    let res = if q.q.trim().is_empty() {
        mem.list_recent_memories(80)
    } else {
        mem.recall_memories_scoped(&q.q, Some(&st.session.manifest.game_id), 80)
    };
    match res {
        Ok(memories) => (StatusCode::OK, Json(json!({ "memories": memories }))).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn observer_playbooks(State(st): State<HttpState>) -> impl IntoResponse {
    let Ok(mem) = st.session.player.memory.lock() else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "memory lock poisoned" })),
        )
            .into_response();
    };
    let mut all = Vec::new();
    for ctx in &st.session.manifest.decision_contexts {
        if let Ok(pbs) = mem.top_active_playbooks(&st.session.manifest.game_id, &ctx.context_id, 20)
        {
            all.extend(pbs);
        }
    }
    Json(json!({ "playbooks": all })).into_response()
}

async fn observer_social(State(st): State<HttpState>) -> impl IntoResponse {
    let Ok(mem) = st.session.player.memory.lock() else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "memory lock poisoned" })),
        )
            .into_response();
    };
    let contacts = mem.list_contacts(None).unwrap_or_default();
    let commitments = mem.list_open_commitments().unwrap_or_default();
    Json(json!({ "contacts": contacts, "commitments": commitments })).into_response()
}

async fn observer_replay(
    State(st): State<HttpState>,
    Query(q): Query<ReplayQuery>,
) -> impl IntoResponse {
    let Some(path) = &st.telemetry_log_path else {
        return Json(
            json!({ "records": [], "total_records": 0, "note": "no --telemetry-log configured" }),
        )
        .into_response();
    };
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Json(json!({ "records": [], "total_records": 0, "path": path })).into_response();
    };
    let limit = q.limit.clamp(1, 2000);
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    let total_records = lines.len();
    let start = total_records.saturating_sub(limit);
    let records: Vec<Value> = lines[start..]
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    Json(json!({
        "path": path,
        "total_records": total_records,
        "returned": records.len(),
        "records": records
    }))
    .into_response()
}

async fn get_player_config(State(st): State<HttpState>) -> impl IntoResponse {
    let Some(path) = &st.player_config_path else {
        return Json(json!({ "error": "no --player-config path configured" })).into_response();
    };
    match std::fs::read_to_string(path) {
        Ok(raw) => {
            let parsed = serde_json::from_str::<Value>(&raw).unwrap_or(Value::Null);
            Json(json!({ "path": path, "raw": raw, "config": parsed })).into_response()
        }
        Err(e) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "path": path, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn put_player_config(
    State(st): State<HttpState>,
    Json(val): Json<Value>,
) -> impl IntoResponse {
    let Some(path) = &st.player_config_path else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "no --player-config path configured" })),
        )
            .into_response();
    };
    let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".into());
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    match std::fs::write(path, pretty) {
        Ok(()) => {
            // Hot-reload decision brain from updated config
            let (_, next_fast, _) = crate::load_brains_from_config(Some(path.as_path()));
            *st.live_decision_brain.write().await = next_fast;
            Json(json!({ "ok": true, "path": path, "reloaded": true })).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn test_brains(State(st): State<HttpState>) -> impl IntoResponse {
    let (slow, fast, _) = crate::load_brains_from_config(st.player_config_path.as_deref());
    *st.live_decision_brain.write().await = fast.clone();

    let mut pre = Map::new();
    pre.insert("hp_pct".into(), json!(35));
    pre.insert("enemy_telegraph_incoming".into(), json!(true));
    let query = DecisionQuery {
        frame: DecisionFrame {
            session_id: "gui_test".into(),
            frame_id: format!("frm_{}", Uuid::new_v4().simple()),
            context_id: "tactical_encounter".into(),
            state_version: 1,
            ttl_ms: 2500,
            issued_at: Utc::now(),
            trusted_preconditions: pre,
            untrusted_fields: None,
            available_atomic_actions: vec!["dodge_backstep".into(), "basic_attack".into()],
        },
        candidates: vec![
            DecisionCandidate {
                id: "atomic:dodge_backstep".into(),
                kind: CandidateKind::Atomic,
                action_name: "dodge_backstep".into(),
                description: "Dodge incoming attack telegraph".into(),
                playbook_id: None,
                sequence_steps: None,
            },
            DecisionCandidate {
                id: "atomic:basic_attack".into(),
                kind: CandidateKind::Atomic,
                action_name: "basic_attack".into(),
                description: "Stand still and trade hits".into(),
                playbook_id: None,
                sequence_steps: None,
            },
            DecisionCandidate {
                id: ESCALATE_UNKNOWN_CANDIDATE.into(),
                kind: CandidateKind::EscalateUnknown,
                action_name: ESCALATE_UNKNOWN_CANDIDATE.into(),
                description: "Escalate if uncertain".into(),
                playbook_id: None,
                sequence_steps: None,
            },
        ],
        active_stance: None,
    };

    let fast_start = Instant::now();
    let fast_res = match fast.decide(&query).await {
        Ok(ans) => json!({
            "ok": true,
            "choice": ans.chosen_candidate_id,
            "confidence": ans.confidence,
            "latency_ms": ans.latency_ms.max(fast_start.elapsed().as_millis() as u64),
            "tag": ans.rationale_tag,
        }),
        Err(e) => json!({
            "ok": false,
            "latency_ms": fast_start.elapsed().as_millis() as u64,
            "error": e.to_string(),
        }),
    };

    let slow_start = Instant::now();
    let slow_req = SlowBrainRequest {
        player_id: st.session.player.player_id.clone(),
        game_id: Some(st.session.manifest.game_id.clone()),
        trigger_reason: "gui_connectivity_check".into(),
        trusted_context: json!({"mode": "connectivity_check", "status": "idle"}),
        untrusted_inputs: vec![],
        memory_excerpts: vec![],
        available_actions: vec![],
        player_foundation: None,
    };
    let slow_res = match slow.deliberate(&slow_req).await {
        Ok(resp) => json!({
            "ok": true,
            "provider": resp.provider_tag,
            "thought": resp.thought_summary,
            "latency_ms": slow_start.elapsed().as_millis() as u64,
        }),
        Err(e) => json!({
            "ok": false,
            "latency_ms": slow_start.elapsed().as_millis() as u64,
            "error": e.to_string(),
        }),
    };

    Json(json!({ "fast_brain": fast_res, "slow_brain": slow_res }))
}

// ======================== Open-Access Channels & Offline Chat ========================

async fn get_channels(State(st): State<HttpState>) -> impl IntoResponse {
    let cfg = st.channels.get_config();
    let items: Vec<Value> = cfg
        .channels
        .iter()
        .map(|c| {
            let token_present = !c.token_env.trim().is_empty()
                && std::env::var(c.token_env.trim())
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false);
            let secret_present = !c.secret_env.trim().is_empty()
                && std::env::var(c.secret_env.trim())
                    .map(|v| !v.trim().is_empty())
                    .unwrap_or(false);
            json!({
                "config": c,
                "inbound_path": format!("/api/v1/channels/inbound/{}", c.kind.as_str()),
                "token_env_set": token_present,
                "secret_env_set": secret_present,
            })
        })
        .collect();
    Json(json!({
        "path": st.channels_config_path,
        "channels": items,
    }))
}

async fn put_channels(
    State(st): State<HttpState>,
    Json(cfg): Json<ChannelsConfig>,
) -> impl IntoResponse {
    if let Some(parent) = st.channels_config_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    let pretty = serde_json::to_string_pretty(&cfg).unwrap_or_else(|_| "{}".into());
    if let Err(e) = std::fs::write(&st.channels_config_path, pretty) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response();
    }
    st.channels.set_config(cfg);
    Json(json!({ "ok": true, "path": st.channels_config_path })).into_response()
}

async fn test_channel(
    State(st): State<HttpState>,
    AxumPath(kind_s): AxumPath<String>,
    Json(body): Json<TestChannelBody>,
) -> impl IntoResponse {
    let Some(kind) = ChannelKind::parse(&kind_s) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": format!("unknown channel kind: {kind_s}") })),
        )
            .into_response();
    };
    let text = body
        .text
        .unwrap_or_else(|| "Hello from Player Harness Open Channel Hub!".into());
    match st
        .channels
        .send_via_channel(kind, body.target.as_deref(), &text)
        .await
    {
        Ok(()) => Json(json!({ "ok": true, "channel": kind.as_str() })).into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "channel": kind.as_str(), "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn inbound_channel(
    State(st): State<HttpState>,
    AxumPath(kind_s): AxumPath<String>,
    Json(payload): Json<Value>,
) -> impl IntoResponse {
    let Some(kind) = ChannelKind::parse(&kind_s) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": format!("unknown channel kind: {kind_s}") })),
        )
            .into_response();
    };
    match parse_inbound_payload(kind, &payload) {
        Ok(InboundParseResult::Challenge(resp)) => (StatusCode::OK, Json(resp)).into_response(),
        Ok(InboundParseResult::Ignored) => {
            (StatusCode::OK, Json(json!({ "ok": true, "ignored": true }))).into_response()
        }
        Ok(InboundParseResult::Message(msg)) => {
            match st
                .channels
                .handle_inbound(&st.session.player, Some(&st.session.manifest.game_id), msg)
                .await
            {
                Ok(ex) => (StatusCode::OK, Json(json!({ "ok": true, "exchange": ex })))
                    .into_response(),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "ok": false, "error": e.to_string() })),
                )
                    .into_response(),
            }
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn list_chat_messages(
    State(st): State<HttpState>,
    Query(q): Query<ChatMessagesQuery>,
) -> impl IntoResponse {
    let Ok(mem) = st.session.player.memory.lock() else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "memory lock poisoned" })),
        )
            .into_response();
    };
    let ch_filter = q
        .channel
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "all");
    match mem.list_chat_messages(ch_filter, q.limit.clamp(1, 500)) {
        Ok(messages) => Json(json!({ "messages": messages })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn send_chat_message(
    State(st): State<HttpState>,
    Json(body): Json<ChatSendBody>,
) -> impl IntoResponse {
    let kind = ChannelKind::parse(&body.channel).unwrap_or(ChannelKind::WebDm);
    if body.text.trim().is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": "message text cannot be empty" })),
        )
            .into_response();
    }
    let inbound = InboundChatMessage {
        channel: kind,
        peer_id: body.peer_id,
        peer_name: body.peer_name,
        text: body.text,
        reply_target: body.reply_target,
    };
    match st
        .channels
        .handle_inbound(
            &st.session.player,
            Some(&st.session.manifest.game_id),
            inbound,
        )
        .await
    {
        Ok(exchange) => Json(json!({ "ok": true, "exchange": exchange })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn create_commitment(
    State(st): State<HttpState>,
    Json(body): Json<CreateCommitmentBody>,
) -> impl IntoResponse {
    let Ok(mem) = st.session.player.memory.lock() else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": "memory lock poisoned" })),
        )
            .into_response();
    };
    let gid = if body.game_id.trim().is_empty() {
        st.session.manifest.game_id.as_str()
    } else {
        body.game_id.as_str()
    };
    match mem.add_commitment(gid, &body.with_who, &body.summary, body.due_at.as_deref()) {
        Ok(id) => Json(json!({ "ok": true, "id": id })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

async fn delete_commitment(
    State(st): State<HttpState>,
    AxumPath(id): AxumPath<i64>,
) -> impl IntoResponse {
    let Ok(mem) = st.session.player.memory.lock() else {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": "memory lock poisoned" })),
        )
            .into_response();
    };
    match mem.delete_commitment(id) {
        Ok(deleted) => Json(json!({ "ok": deleted, "id": id })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "ok": false, "error": e.to_string() })),
        )
            .into_response(),
    }
}

/// Strictly read-only Observer Telemetry WebSocket stream (never reads inbound commands).
async fn ws_telemetry_readonly(
    ws: WebSocketUpgrade,
    State(st): State<HttpState>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_readonly_telemetry(socket, st))
}

async fn handle_readonly_telemetry(mut socket: WebSocket, st: HttpState) {
    let mut rx = st.session.player.telemetry.subscribe_readonly();
    while let Ok(rec) = rx.recv().await {
        if let Ok(text) = serde_json::to_string(&rec)
            && socket.send(Message::Text(text.into())).await.is_err()
        {
            break;
        }
    }
}
