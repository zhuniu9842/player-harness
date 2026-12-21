//! Zero-hardcoding, configuration-driven autonomous AI player runner (`player-bridge`).
//!
//! Reads an external player profile JSON + optional `.env.local` secrets file, instantiates
//! configured `SlowBrainProvider` (with optional fallback) + `DecisionBrainProvider`, connects
//! to any OGAP v0.2 WebSocket plugin, and drives the observe -> deliberate -> act -> Playbook
//! causal feedback loop.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use harness_core::ogap::{
    DecisionFrame, JsonRpcNotification, METHOD_ACTION_RESULT, METHOD_DECISION_FRAME, METHOD_EVENT,
    MockOgapPlugin, ObserveParams, OgapPlugin, PlayerAuth, PlayerAuthKind, WsOgapPluginClient,
};
use harness_core::{
    CandidateKind, ChannelsConfig, CliSubprocessConfig, CliSubprocessSlowBrain,
    DecisionBrainProvider, DecisionCandidate, DecisionQuery, DisabledDecisionBrain,
    ESCALATE_UNKNOWN_CANDIDATE, FallbackSlowBrain, HttpDecisionsConfig, HttpDecisionsProvider,
    InMemoryTelemetrySink, JsonlTelemetrySink, MemoryLayer, MemoryScope, MockSlowBrain,
    MultiChannelRouter, OpenAiCompatConfig, OpenAiCompatSlowBrain, PlayerMemoryStore,
    PlayerRuntime, Provenance, RiskGovernorConfig, SessionRuntime, SlowBrainProvider,
    SlowBrainRequest, SlowBrainResponse, TelemetrySink, UntrustedSnippet,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SlowBrainSpec {
    CliSubprocess(CliSubprocessConfig),
    OpenaiCompat(OpenAiCompatConfig),
    Mock {
        #[serde(default)]
        thought: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DecisionBrainSpec {
    HttpDecisions(HttpDecisionsConfig),
    Disabled,
}

#[derive(Debug, Deserialize)]
struct AuthSpec {
    #[serde(default = "default_auth_kind")]
    kind: PlayerAuthKind,
    account_id: String,
    secret_env: String,
}

fn default_auth_kind() -> PlayerAuthKind {
    PlayerAuthKind::PlayerCredentials
}

#[derive(Debug, Deserialize)]
struct StallGuardConfig {
    /// Consecutive identical action/state repeats before injecting factual repetition notice and backing off.
    #[serde(default = "default_repeat_threshold")]
    repeat_threshold: u32,
    /// Upper bound for adaptive backoff sleep between ticks when stalled/idle.
    #[serde(default = "default_max_backoff_ms")]
    max_backoff_ms: u64,
}

impl Default for StallGuardConfig {
    fn default() -> Self {
        Self {
            repeat_threshold: default_repeat_threshold(),
            max_backoff_ms: default_max_backoff_ms(),
        }
    }
}

fn default_repeat_threshold() -> u32 {
    3
}

fn default_max_backoff_ms() -> u64 {
    60_000
}

#[derive(Debug, Deserialize)]
struct PlayerBridgeConfig {
    player_id: String,
    #[serde(default)]
    plugin_ws: Option<String>,
    #[serde(default)]
    proxy_url: Option<String>,
    #[serde(default)]
    proxy_url_env: Option<String>,
    auth: AuthSpec,
    #[serde(default)]
    memory_db: Option<String>,
    #[serde(default)]
    telemetry_log: Option<String>,
    #[serde(default = "default_tick_ms")]
    tick_interval_ms: u64,
    #[serde(default)]
    stall_guard: StallGuardConfig,
    slow_brain: SlowBrainSpec,
    #[serde(default)]
    slow_brain_fallback: Option<SlowBrainSpec>,
    #[serde(default = "default_decision_spec")]
    decision_brain: DecisionBrainSpec,
    #[serde(default)]
    risk_governor: RiskGovernorConfig,
    #[serde(default)]
    channels: Option<ChannelsConfig>,
    /// Optional custom Player Sovereignty foundation rule (defaults to built-in `DEFAULT_PLAYER_FOUNDATION`).
    #[serde(default)]
    player_foundation: Option<String>,
}

fn default_tick_ms() -> u64 {
    5000
}

fn default_decision_spec() -> DecisionBrainSpec {
    DecisionBrainSpec::Disabled
}

fn load_env_file(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if !path.exists() {
        return Ok(());
    }
    let content = std::fs::read_to_string(path)?;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() && std::env::var_os(key).is_none() {
                // SAFETY: executed single-threaded during startup before spawning tasks.
                unsafe { std::env::set_var(key, val) };
            }
        }
    }
    Ok(())
}

fn build_slow_brain(
    spec: SlowBrainSpec,
    default_proxy: Option<&str>,
) -> Arc<dyn SlowBrainProvider> {
    match spec {
        SlowBrainSpec::CliSubprocess(mut cfg) => {
            if cfg.proxy_url.is_none() {
                cfg.proxy_url = default_proxy.map(str::to_string);
            }
            Arc::new(CliSubprocessSlowBrain::new(cfg))
        }
        SlowBrainSpec::OpenaiCompat(mut cfg) => {
            if cfg.proxy_url.is_none() {
                cfg.proxy_url = default_proxy.map(str::to_string);
            }
            Arc::new(OpenAiCompatSlowBrain::new(cfg))
        }
        SlowBrainSpec::Mock { thought } => Arc::new(MockSlowBrain {
            fixed_response: SlowBrainResponse {
                thought_summary: if thought.is_empty() {
                    "observing environment".into()
                } else {
                    thought
                },
                provider_tag: "mock".into(),
                ..Default::default()
            },
            fail_always: false,
        }),
    }
}

fn build_decision_brain(
    spec: DecisionBrainSpec,
    default_proxy: Option<&str>,
) -> Arc<dyn DecisionBrainProvider> {
    match spec {
        DecisionBrainSpec::HttpDecisions(mut cfg) => {
            if cfg.proxy_url.is_none() {
                cfg.proxy_url = default_proxy.map(str::to_string);
            }
            Arc::new(HttpDecisionsProvider::new(cfg))
        }
        DecisionBrainSpec::Disabled => Arc::new(DisabledDecisionBrain),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let config_path = arg_value(&args, "--config").unwrap_or_else(|| "players/player_01.json".into());
    let env_file = arg_value(&args, "--env-file").unwrap_or_else(|| ".env.local".into());
    let plugin_ws_override = arg_value(&args, "--plugin-ws");
    let proxy_override = arg_value(&args, "--proxy");
    let test_brains = args.iter().any(|a| a == "--test-brains");
    let max_ticks = arg_value(&args, "--max-ticks").and_then(|s| s.parse::<u64>().ok());

    load_env_file(Path::new(&env_file))?;

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let raw_cfg = std::fs::read_to_string(&config_path)
        .map_err(|e| format!("failed to read config `{config_path}`: {e}"))?;
    let cfg: PlayerBridgeConfig = serde_json::from_str(&raw_cfg)
        .map_err(|e| format!("invalid JSON in `{config_path}`: {e}"))?;

    let resolved_proxy = proxy_override
        .or(cfg.proxy_url.clone())
        .or_else(|| {
            cfg.proxy_url_env
                .as_deref()
                .and_then(|k| std::env::var(k).ok())
                .filter(|v| !v.trim().is_empty())
        });
    if let Some(ref p) = resolved_proxy {
        tracing::info!(proxy = %p, "configured outbound proxy for brain providers");
    }

    let primary_slow = build_slow_brain(cfg.slow_brain, resolved_proxy.as_deref());
    let slow_brain: Arc<dyn SlowBrainProvider> = match cfg.slow_brain_fallback {
        Some(fb) => Arc::new(FallbackSlowBrain::new(
            primary_slow,
            build_slow_brain(fb, resolved_proxy.as_deref()),
        )),
        None => primary_slow,
    };
    let decision_brain = build_decision_brain(cfg.decision_brain, resolved_proxy.as_deref());

    if test_brains {
        run_brain_self_test(&cfg.player_id, slow_brain.as_ref(), decision_brain.as_ref()).await?;
        return Ok(());
    }

    let memory = match &cfg.memory_db {
        Some(p) => {
            if let Some(parent) = Path::new(p).parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
            }
            PlayerMemoryStore::open(p)?
        }
        None => PlayerMemoryStore::open_in_memory()?,
    };
    let telemetry: Arc<dyn TelemetrySink> = match &cfg.telemetry_log {
        Some(p) => JsonlTelemetrySink::open(p)?,
        None => InMemoryTelemetrySink::new(),
    };
    let contact = MultiChannelRouter::new(
        cfg.channels.unwrap_or_default(),
        resolved_proxy.clone(),
    );

    let player = PlayerRuntime::new(
        cfg.player_id.clone(),
        Arc::new(Mutex::new(memory)),
        slow_brain.clone(),
        telemetry,
        contact,
    );

    let secret = std::env::var(&cfg.auth.secret_env).unwrap_or_else(|_| "local_dev_secret".into());
    let plugin_ws = plugin_ws_override.or(cfg.plugin_ws);
    let plugin: Arc<dyn OgapPlugin> = match plugin_ws {
        Some(url) => {
            tracing::info!(%url, "connecting to external OGAP v0.2 plugin");
            WsOgapPluginClient::connect(&url)
                .await
                .map_err(|e| format!("ws plugin connect failed: {} ({})", e.message, e.code))?
        }
        None => {
            tracing::info!("no plugin_ws configured; using built-in MockOgapPlugin");
            Arc::new(MockOgapPlugin::new())
        }
    };

    let session = SessionRuntime::connect(
        player.clone(),
        plugin.clone(),
        decision_brain,
        PlayerAuth {
            kind: cfg.auth.kind,
            account_id: cfg.auth.account_id,
            secret,
        },
        cfg.risk_governor,
    )
    .await?;

    tracing::info!(
        player_id = %cfg.player_id,
        game_id = %session.manifest.game_id,
        session_id = %session.session_id,
        "autonomous player session online"
    );

    // Spawn notification pump for DecisionFrames, ActionResults & high-urgency event wakeups
    let session_bg = session.clone();
    let event_wakeup = Arc::new(tokio::sync::Notify::new());
    let wakeup_bg = event_wakeup.clone();
    let mut notif_rx = plugin.subscribe_notifications();
    let notif_task = tokio::spawn(async move {
        while let Ok(notif) = notif_rx.recv().await {
            if notif.method == METHOD_EVENT {
                wakeup_bg.notify_one();
            }
            handle_plugin_notification(&session_bg, notif).await;
        }
    });

    // Main slow-brain autonomous deliberation & offline commitment loop (with generic stall guard & event wakeup)
    let mut tick: u64 = 0;
    let mut last_loop_sig = String::new();
    let mut repeat_count: u32 = 0;
    loop {
        if let Some(limit) = max_ticks
            && tick >= limit
        {
            break;
        }
        tick += 1;

        let _ = player.poll_due_commitments(Utc::now()).await;

        let obs = plugin
            .observe(ObserveParams {
                session_id: session.session_id.clone(),
                channel: None,
            })
            .await
            .map_err(|e| format!("observe failed: {} ({})", e.message, e.code))?;

        let memories = {
            let mem = player.memory.lock().expect("memory lock");
            let query_hint = obs
                .untrusted_fields
                .get("recent_chat")
                .and_then(Value::as_array)
                .and_then(|arr| arr.last())
                .and_then(|v| v.get("text").or_else(|| v.get("sender")).and_then(Value::as_str))
                .unwrap_or("");
            let mut found = if query_hint.trim().is_empty() {
                Vec::new()
            } else {
                mem.recall_memories_scoped(query_hint, Some(&session.manifest.game_id), 6)
                    .unwrap_or_default()
            };
            if found.is_empty() {
                found = mem.list_recent_memories(6).unwrap_or_default();
            }
            found
        };

        let mut trusted_ctx = json!({
            "game_id": session.manifest.game_id,
            "channel": obs.channel,
            "state_version": obs.state_version,
            "trusted_meta": obs.trusted_meta,
        });
        if repeat_count >= cfg.stall_guard.repeat_threshold
            && let Some(obj) = trusted_ctx.as_object_mut()
        {
            obj.insert(
                "repetition_notice".into(),
                json!({
                    "consecutive_identical_ticks": repeat_count,
                    "note": "Recent actions produced the same observed state repeatedly."
                }),
            );
        }

        let has_untrusted_input = !obs.untrusted_fields.is_empty();
        let req = SlowBrainRequest {
            player_id: cfg.player_id.clone(),
            game_id: Some(session.manifest.game_id.clone()),
            trigger_reason: format!("autonomous_tick_{tick}"),
            trusted_context: trusted_ctx,
            untrusted_inputs: vec![UntrustedSnippet {
                source: format!("observe:{}", obs.channel),
                payload: Value::Object(obs.untrusted_fields),
            }],
            memory_excerpts: memories,
            available_actions: session
                .manifest
                .actions
                .iter()
                .map(|a| a.name.clone())
                .collect(),
            player_foundation: cfg.player_foundation.clone(),
        };

        let mut action_sig = String::new();
        match slow_brain.deliberate(&req).await {
            Ok(resp) => {
                tracing::info!(
                    tick,
                    provider = %resp.provider_tag,
                    thought = %resp.thought_summary,
                    actions = resp.proposed_actions.len(),
                    "slow-brain deliberation completed"
                );
                if resp.active_stance.is_some() {
                    session.set_active_stance(resp.active_stance.clone()).await;
                }
                for mw in resp.memory_writes {
                    let scope = if mw.scope == "game" {
                        MemoryScope::Game(session.manifest.game_id.clone())
                    } else {
                        MemoryScope::Global
                    };
                    if let Ok(mem) = player.memory.lock() {
                        let _ = mem.save_memory_scoped(
                            scope,
                            &session.manifest.game_id,
                            MemoryLayer::Episodic,
                            Provenance::SelfReflection,
                            &mw.entities,
                            &mw.content,
                            0.6,
                        );
                    }
                }
                if let Ok(mem) = player.memory.lock() {
                    for cw in resp.commitment_writes {
                        let gid = if cw.game_id.trim().is_empty() {
                            session.manifest.game_id.as_str()
                        } else {
                            cw.game_id.as_str()
                        };
                        let _ = mem.add_commitment(
                            gid,
                            &cw.with_who,
                            &cw.summary,
                            cw.due_at.as_deref(),
                        );
                    }
                    for cu in resp.contact_updates {
                        let gid = if cu.game_id.trim().is_empty() {
                            session.manifest.game_id.as_str()
                        } else {
                            cu.game_id.as_str()
                        };
                        let _ = mem.upsert_contact(
                            gid,
                            &cu.in_game_name,
                            cu.external_contact.as_deref(),
                            &cu.notes,
                        );
                    }
                }
                for act in resp.proposed_actions {
                    action_sig.push_str(&act.action_name);
                    action_sig.push(';');
                    let trace_id = format!("pb_{}", Uuid::new_v4().simple());
                    match session
                        .execute_slow_action_with_context(
                            trace_id,
                            act.action_name.clone(),
                            act.args,
                            None,
                            has_untrusted_input,
                        )
                        .await
                    {
                        Ok(res) => tracing::info!(
                            action = %act.action_name,
                            handle = %res.action_handle,
                            sv = res.state_version,
                            "slow-brain action accepted"
                        ),
                        Err(e) => tracing::warn!(
                            action = %act.action_name,
                            error = %e,
                            "slow-brain action rejected"
                        ),
                    }
                }
            }
            Err(e) => {
                tracing::warn!(tick, error = %e, "slow-brain deliberation failed");
            }
        }

        let cur_sig = format!(
            "{}|{}|{}",
            obs.channel,
            serde_json::to_string(&obs.trusted_meta).unwrap_or_default(),
            action_sig
        );
        if cur_sig == last_loop_sig {
            repeat_count = repeat_count.saturating_add(1);
        } else {
            last_loop_sig = cur_sig;
            repeat_count = 0;
        }

        if tick.is_multiple_of(10) {
            let _ = player.run_sleep_consolidation(20);
        }

        if max_ticks.is_some_and(|limit| tick >= limit) {
            break;
        }

        let sleep_ms = if repeat_count >= cfg.stall_guard.repeat_threshold {
            let shift = (repeat_count - cfg.stall_guard.repeat_threshold).min(5);
            cfg.tick_interval_ms
                .saturating_mul(1u64 << shift)
                .min(cfg.stall_guard.max_backoff_ms)
        } else {
            cfg.tick_interval_ms
        };
        if sleep_ms > cfg.tick_interval_ms {
            tracing::info!(
                repeat_count,
                sleep_ms,
                "stall guard backoff active; will wake immediately on incoming game event"
            );
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(sleep_ms)) => {}
            _ = event_wakeup.notified() => {
                repeat_count = 0;
                tracing::info!("woke immediately on incoming OGAP event");
            }
        }
    }

    notif_task.abort();
    Ok(())
}

async fn handle_plugin_notification(session: &Arc<SessionRuntime>, notif: JsonRpcNotification) {
    match notif.method.as_str() {
        METHOD_DECISION_FRAME => {
            if let Ok(frame) = serde_json::from_value::<DecisionFrame>(notif.params) {
                match session.handle_decision_frame(frame).await {
                    Ok(out) => tracing::debug!(?out, "decision frame handled"),
                    Err(e) => tracing::warn!(error = %e, "decision frame handling error"),
                }
            }
        }
        METHOD_ACTION_RESULT => {
            if let Ok(ar) = serde_json::from_value(notif.params) {
                let _ = session.handle_action_result(ar).await;
            }
        }
        METHOD_EVENT => {
            tracing::debug!(params = %notif.params, "ogap event received");
        }
        _ => {}
    }
}

async fn run_brain_self_test(
    player_id: &str,
    slow: &dyn SlowBrainProvider,
    fast: &dyn DecisionBrainProvider,
) -> Result<(), Box<dyn std::error::Error>> {
    println!("=== 1. Testing Fast Brain (DecisionBrainProvider) ===");
    let mut pre = Map::new();
    pre.insert("hp_pct".into(), json!(35));
    pre.insert("enemy_telegraph_incoming".into(), json!(true));
    let query = DecisionQuery {
        frame: DecisionFrame {
            session_id: "self_test".into(),
            frame_id: "frm_test_01".into(),
            context_id: "tactical_encounter".into(),
            state_version: 1,
            ttl_ms: 2000,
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
                description: "Backstep out of incoming attack telegraph while low HP".into(),
                playbook_id: None,
                sequence_steps: None,
            },
            DecisionCandidate {
                id: "atomic:basic_attack".into(),
                kind: CandidateKind::Atomic,
                action_name: "basic_attack".into(),
                description: "Stand still and trade hits with basic attack".into(),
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
    match fast.decide(&query).await {
        Ok(ans) => println!(
            "  [OK] Fast Brain chose `{}` (confidence={:.2}, latency={}ms, tag={})",
            ans.chosen_candidate_id, ans.confidence, ans.latency_ms, ans.rationale_tag
        ),
        Err(e) => println!("  [FAIL] Fast Brain error: {e}"),
    }

    println!("=== 2. Testing Slow Brain (SlowBrainProvider) ===");
    let req = SlowBrainRequest {
        player_id: player_id.into(),
        game_id: Some("self_test_world".into()),
        trigger_reason: "brain_connectivity_check".into(),
        trusted_context: json!({"scene": "central_square", "status": "idle"}),
        untrusted_inputs: vec![],
        memory_excerpts: vec![],
        available_actions: vec!["move_to".into()],
        player_foundation: None,
    };
    match slow.deliberate(&req).await {
        Ok(resp) => println!(
            "  [OK] Slow Brain ({}) replied: thought=`{}` proposed_actions={}",
            resp.provider_tag,
            resp.thought_summary,
            resp.proposed_actions.len()
        ),
        Err(e) => println!("  [FAIL] Slow Brain error: {e}"),
    }
    Ok(())
}

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == key)
        .map(|w| w[1].clone())
}
