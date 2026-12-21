//! Manifest-driven MCP (Model Context Protocol, JSON-RPC 2.0 over stdio) server.
//!
//! Every mutating `game_act` tool call routes through `SessionRuntime::execute_slow_action`,
//! automatically acquiring `SLOW_OVERRIDE`, preempting conflicting fast-brain handles via
//! `ogap/cancel`, enforcing `RiskGovernor` caps, and releasing the lease upon completion.

use std::sync::Arc;

use harness_core::ogap::{ObserveParams, SequenceStep};
use harness_core::{MemoryLayer, MemoryScope, Provenance, SessionRuntime};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use uuid::Uuid;

pub struct McpContext {
    pub session: Arc<SessionRuntime>,
}

pub async fn run_mcp_stdio(ctx: Arc<McpContext>) -> std::io::Result<()> {
    let stdin = BufReader::new(tokio::io::stdin());
    let mut stdout = tokio::io::stdout();
    let mut lines = stdin.lines();

    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("parse error: {e}") }
                });
                write_json_line(&mut stdout, &err).await?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        let Some(req_id) = id else {
            continue;
        };

        let resp = handle_mcp_request(&ctx, req_id, method, &params).await;
        write_json_line(&mut stdout, &resp).await?;
    }

    Ok(())
}

pub async fn handle_mcp_request(
    ctx: &McpContext,
    req_id: Value,
    method: &str,
    params: &Value,
) -> Value {
    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "player-harness",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({ "jsonrpc": "2.0", "id": req_id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "result": { "tools": tool_definitions() }
        }),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let result = dispatch_tool(ctx, name, &args).await;
            json!({ "jsonrpc": "2.0", "id": req_id, "result": result })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "error": { "code": -32601, "message": format!("unknown method: {method}") }
        }),
    }
}

async fn write_json_line(stdout: &mut tokio::io::Stdout, val: &Value) -> std::io::Result<()> {
    let mut s = serde_json::to_string(val).unwrap_or_else(|_| "{}".into());
    s.push('\n');
    stdout.write_all(s.as_bytes()).await?;
    stdout.flush().await
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "game_manifest",
            "description": "Inspect the active game's OGAP v0.2 manifest (observation channels, legal actions, risk tiers, decision contexts, and parity declaration).",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "game_observe",
            "description": "Read a taint-separated observation channel ({trusted_meta, untrusted_fields}).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "channel": { "type": "string", "description": "Optional channel name from game_manifest" }
                }
            }
        },
        {
            "name": "game_act",
            "description": "Execute any action declared in game_manifest. Acquires SLOW_OVERRIDE lease, preempts conflicting fast actions, and enforces risk caps.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action_name": { "type": "string" },
                    "args": { "type": "object" },
                    "trace_id": { "type": "string" },
                    "expected_state_version": { "type": "integer", "minimum": 0 }
                },
                "required": ["action_name"]
            }
        },
        {
            "name": "playbook_upsert",
            "description": "Create or evolve a game-scoped multi-step Playbook for fast-brain execution.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "context_id": { "type": "string" },
                    "name": { "type": "string" },
                    "trigger_conditions": { "type": "object" },
                    "steps": { "type": "array", "items": { "type": "object" } }
                },
                "required": ["context_id", "name", "steps"]
            }
        },
        {
            "name": "playbook_list",
            "description": "List top active Playbooks and their causal success statistics for a decision context.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "context_id": { "type": "string" },
                    "limit": { "type": "integer", "default": 8 }
                },
                "required": ["context_id"]
            }
        },
        {
            "name": "playbook_retire",
            "description": "Retire an underperforming Playbook by ID.",
            "inputSchema": {
                "type": "object",
                "properties": { "playbook_id": { "type": "integer" } },
                "required": ["playbook_id"]
            }
        },
        {
            "name": "memory_save",
            "description": "Save a scoped memory note (global across games, or game-scoped to the active game).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "enum": ["global", "game"], "default": "global" },
                    "entities": { "type": "string" },
                    "content": { "type": "string" },
                    "importance": { "type": "number", "default": 0.5 }
                },
                "required": ["content"]
            }
        },
        {
            "name": "memory_recall",
            "description": "Search global + active-game scoped memories (never leaks other games' game-scoped mechanics).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "default": 8 }
                },
                "required": ["query"]
            }
        },
        {
            "name": "contact_upsert",
            "description": "Record or update a player contact across games.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "in_game_name": { "type": "string" },
                    "external_contact": { "type": "string" },
                    "notes": { "type": "string" }
                },
                "required": ["in_game_name", "notes"]
            }
        },
        {
            "name": "commitment_add",
            "description": "Record an agreement or scheduled plan with another player.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "with_who": { "type": "string" },
                    "summary": { "type": "string" },
                    "due_at": { "type": "string" }
                },
                "required": ["with_who", "summary"]
            }
        },
        {
            "name": "commitments_list",
            "description": "List open commitments across games.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        }
    ])
}

fn ok_text(val: Value) -> Value {
    json!({
        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&val).unwrap_or_default() }]
    })
}

fn err_text(msg: impl Into<String>) -> Value {
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": msg.into() }]
    })
}

async fn dispatch_tool(ctx: &McpContext, name: &str, args: &Value) -> Value {
    let game_id = ctx.session.manifest.game_id.as_str();
    match name {
        "game_manifest" => ok_text(json!(ctx.session.manifest)),
        "game_observe" => {
            let channel = args.get("channel").and_then(Value::as_str).map(String::from);
            match ctx
                .session
                .plugin
                .observe(ObserveParams {
                    session_id: ctx.session.session_id.clone(),
                    channel,
                })
                .await
            {
                Ok(obs) => ok_text(json!(obs)),
                Err(e) => err_text(format!("observe error {}: {}", e.code, e.message)),
            }
        }
        "game_act" => {
            let Some(action_name) = args.get("action_name").and_then(Value::as_str) else {
                return err_text("missing action_name");
            };
            let act_args: Map<String, Value> = args
                .get("args")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let trace_id = args
                .get("trace_id")
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| format!("mcp_{}", Uuid::new_v4().simple()));
            let expected_sv = args.get("expected_state_version").and_then(Value::as_u64);

            match ctx
                .session
                .execute_slow_action(trace_id, action_name.to_string(), act_args, expected_sv)
                .await
            {
                Ok(res) => ok_text(json!(res)),
                Err(e) => err_text(e.to_string()),
            }
        }
        "playbook_upsert" => {
            let Some(context_id) = args.get("context_id").and_then(Value::as_str) else {
                return err_text("missing context_id");
            };
            let Some(pb_name) = args.get("name").and_then(Value::as_str) else {
                return err_text("missing name");
            };
            let steps: Vec<SequenceStep> = match args
                .get("steps")
                .cloned()
                .and_then(|v| serde_json::from_value(v).ok())
            {
                Some(s) => s,
                None => return err_text("invalid steps array"),
            };
            let trig = args
                .get("trigger_conditions")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let Ok(mem) = ctx.session.player.memory.lock() else {
                return err_text("memory lock poisoned");
            };
            match mem.upsert_playbook(game_id, context_id, pb_name, &trig, &steps) {
                Ok(id) => ok_text(json!({ "playbook_id": id })),
                Err(e) => err_text(e.to_string()),
            }
        }
        "playbook_list" => {
            let Some(context_id) = args.get("context_id").and_then(Value::as_str) else {
                return err_text("missing context_id");
            };
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8) as usize;
            let Ok(mem) = ctx.session.player.memory.lock() else {
                return err_text("memory lock poisoned");
            };
            match mem.top_active_playbooks(game_id, context_id, limit) {
                Ok(pbs) => ok_text(json!({ "playbooks": pbs })),
                Err(e) => err_text(e.to_string()),
            }
        }
        "playbook_retire" => {
            let Some(pb_id) = args.get("playbook_id").and_then(Value::as_i64) else {
                return err_text("missing playbook_id");
            };
            let Ok(mem) = ctx.session.player.memory.lock() else {
                return err_text("memory lock poisoned");
            };
            match mem.retire_playbook(pb_id) {
                Ok(()) => ok_text(json!({ "retired": true, "playbook_id": pb_id })),
                Err(e) => err_text(e.to_string()),
            }
        }
        "memory_save" => {
            let entities = args.get("entities").and_then(Value::as_str).unwrap_or("");
            let Some(content) = args.get("content").and_then(Value::as_str) else {
                return err_text("missing content");
            };
            let scope = match args.get("scope").and_then(Value::as_str) {
                Some("game") => MemoryScope::Game(game_id.to_string()),
                _ => MemoryScope::Global,
            };
            let importance = args.get("importance").and_then(Value::as_f64).unwrap_or(0.5);
            let Ok(mem) = ctx.session.player.memory.lock() else {
                return err_text("memory lock poisoned");
            };
            match mem.save_memory_scoped(
                scope,
                game_id,
                MemoryLayer::Episodic,
                Provenance::SelfReflection,
                entities,
                content,
                importance,
            ) {
                Ok(id) => ok_text(json!({ "saved_id": id })),
                Err(e) => err_text(e.to_string()),
            }
        }
        "memory_recall" => {
            let Some(query) = args.get("query").and_then(Value::as_str) else {
                return err_text("missing query");
            };
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(8) as usize;
            let Ok(mem) = ctx.session.player.memory.lock() else {
                return err_text("memory lock poisoned");
            };
            match mem.recall_memories_scoped(query, Some(game_id), limit) {
                Ok(entries) => ok_text(json!({ "memories": entries })),
                Err(e) => err_text(e.to_string()),
            }
        }
        "contact_upsert" => {
            let Some(in_game_name) = args.get("in_game_name").and_then(Value::as_str) else {
                return err_text("missing in_game_name");
            };
            let notes = args.get("notes").and_then(Value::as_str).unwrap_or("");
            let ext = args.get("external_contact").and_then(Value::as_str);
            let Ok(mem) = ctx.session.player.memory.lock() else {
                return err_text("memory lock poisoned");
            };
            match mem.upsert_contact(game_id, in_game_name, ext, notes) {
                Ok(()) => ok_text(json!({ "ok": true })),
                Err(e) => err_text(e.to_string()),
            }
        }
        "commitment_add" => {
            let Some(with_who) = args.get("with_who").and_then(Value::as_str) else {
                return err_text("missing with_who");
            };
            let Some(summary) = args.get("summary").and_then(Value::as_str) else {
                return err_text("missing summary");
            };
            let due_at = args.get("due_at").and_then(Value::as_str);
            let Ok(mem) = ctx.session.player.memory.lock() else {
                return err_text("memory lock poisoned");
            };
            match mem.add_commitment(game_id, with_who, summary, due_at) {
                Ok(id) => ok_text(json!({ "commitment_id": id })),
                Err(e) => err_text(e.to_string()),
            }
        }
        "commitments_list" => {
            let Ok(mem) = ctx.session.player.memory.lock() else {
                return err_text("memory lock poisoned");
            };
            match mem.list_open_commitments() {
                Ok(items) => ok_text(json!({ "commitments": items })),
                Err(e) => err_text(e.to_string()),
            }
        }
        other => err_text(format!("unknown tool: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use harness_core::ogap::{MockOgapPlugin, PlayerAuth, PlayerAuthKind};
    use harness_core::{
        DisabledDecisionBrain, InMemoryContactChannel, InMemoryTelemetrySink, MockSlowBrain,
        PlayerMemoryStore, PlayerRuntime, RiskGovernorConfig, SlowBrainResponse, TelemetryKind,
    };

    #[tokio::test]
    async fn mcp_game_act_acquires_and_releases_slow_override_lease() {
        let mem = Arc::new(Mutex::new(PlayerMemoryStore::open_in_memory().unwrap()));
        let slow = Arc::new(MockSlowBrain {
            fixed_response: SlowBrainResponse {
                thought_summary: "ok".into(),
                provider_tag: "mock".into(),
                ..Default::default()
            },
            fail_always: false,
        });
        let sink = InMemoryTelemetrySink::new();
        let contact = InMemoryContactChannel::new(5);
        let player = PlayerRuntime::new("mcp_tester", mem, slow, sink.clone(), contact);

        let plugin = Arc::new(MockOgapPlugin::new());
        let session = SessionRuntime::connect(
            player,
            plugin,
            Arc::new(DisabledDecisionBrain),
            PlayerAuth {
                kind: PlayerAuthKind::PlayerCredentials,
                account_id: "mcp_tester".into(),
                secret: "sec".into(),
            },
            RiskGovernorConfig::default(),
        )
        .await
        .unwrap();

        let ctx = McpContext { session };
        let resp = handle_mcp_request(
            &ctx,
            json!(1),
            "tools/call",
            &json!({
                "name": "game_act",
                "arguments": {
                    "action_name": "move_to",
                    "args": { "x": 42, "y": 84 }
                }
            }),
        )
        .await;
        assert!(resp["result"]["isError"].is_null());
        let recs = sink.snapshot();
        assert!(
            recs.iter()
                .filter(|r| r.kind == TelemetryKind::LeaseTransition)
                .count()
                >= 2
        );
    }
}
