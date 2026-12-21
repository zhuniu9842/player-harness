mod mcp;
mod ws;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Utc;
use harness_core::ogap::{
    MockOgapPlugin, OgapPlugin, PlayerAuth, PlayerAuthKind, WsOgapPluginClient,
};
use harness_core::{
    ChannelsConfig, CliSubprocessConfig, CliSubprocessSlowBrain, DecisionBrainProvider,
    DisabledDecisionBrain, FallbackSlowBrain, HttpDecisionsConfig, HttpDecisionsProvider,
    InMemoryTelemetrySink, JsonlTelemetrySink, MockSlowBrain, MultiChannelRouter,
    OpenAiCompatConfig, OpenAiCompatSlowBrain, PlayerMemoryStore, PlayerRuntime,
    RiskGovernorConfig, SessionRuntime, SlowBrainProvider, SlowBrainResponse, TelemetrySink,
};
use serde::Deserialize;
use tracing_subscriber::EnvFilter;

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
struct GatewayPlayerFile {
    #[serde(default)]
    proxy_url: Option<String>,
    #[serde(default)]
    proxy_url_env: Option<String>,
    #[serde(default)]
    slow_brain: Option<SlowBrainSpec>,
    #[serde(default)]
    slow_brain_fallback: Option<SlowBrainSpec>,
    #[serde(default)]
    decision_brain: Option<DecisionBrainSpec>,
}

fn load_env_file(path: &Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() && std::env::var_os(key).is_none() {
                // SAFETY: single-threaded startup before spawning async tasks.
                unsafe { std::env::set_var(key, val) };
            }
        }
    }
}

fn build_slow(spec: SlowBrainSpec, default_proxy: Option<&str>) -> Arc<dyn SlowBrainProvider> {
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

pub(crate) fn load_brains_from_config(
    path: Option<&Path>,
) -> (
    Arc<dyn SlowBrainProvider>,
    Arc<dyn DecisionBrainProvider>,
    Option<String>,
) {
    let fallback_slow: Arc<dyn SlowBrainProvider> = Arc::new(MockSlowBrain {
        fixed_response: SlowBrainResponse {
            thought_summary: "gateway_default_mock".into(),
            chat_reply: Some(
                "No live slow_brain configured yet — open Settings to connect your model.".into(),
            ),
            provider_tag: "mock_unconfigured".into(),
            ..Default::default()
        },
        fail_always: false,
    });
    let fallback_fast: Arc<dyn DecisionBrainProvider> = Arc::new(DisabledDecisionBrain);

    let Some(p) = path else {
        return (fallback_slow, fallback_fast, None);
    };
    let Ok(raw) = std::fs::read_to_string(p) else {
        return (fallback_slow, fallback_fast, None);
    };
    let Ok(cfg) = serde_json::from_str::<GatewayPlayerFile>(&raw) else {
        return (fallback_slow, fallback_fast, None);
    };

    let resolved_proxy = cfg.proxy_url.or_else(|| {
        cfg.proxy_url_env
            .as_deref()
            .and_then(|k| std::env::var(k).ok())
            .filter(|v| !v.trim().is_empty())
    });

    let slow: Arc<dyn SlowBrainProvider> = match cfg.slow_brain {
        Some(primary) => {
            let p_brain = build_slow(primary, resolved_proxy.as_deref());
            match cfg.slow_brain_fallback {
                Some(fb) => Arc::new(FallbackSlowBrain::new(
                    p_brain,
                    build_slow(fb, resolved_proxy.as_deref()),
                )),
                None => p_brain,
            }
        }
        None => fallback_slow,
    };

    let fast: Arc<dyn DecisionBrainProvider> = match cfg.decision_brain {
        Some(DecisionBrainSpec::HttpDecisions(mut dcfg)) => {
            if dcfg.proxy_url.is_none() {
                dcfg.proxy_url = resolved_proxy.clone();
            }
            Arc::new(HttpDecisionsProvider::new(dcfg))
        }
        _ => fallback_fast,
    };

    (slow, fast, resolved_proxy)
}

fn load_channels_config(path: &Path) -> ChannelsConfig {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<ChannelsConfig>(&raw).ok())
        .unwrap_or_default()
}

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let mcp_mode = args.iter().any(|a| a == "--mcp");
    let bind = arg_value(&args, "--bind").unwrap_or_else(|| "127.0.0.1:8787".to_string());
    let player_id = arg_value(&args, "--player-id").unwrap_or_else(|| "ai_player_01".to_string());
    let account = arg_value(&args, "--account").unwrap_or_else(|| player_id.clone());
    let secret = arg_value(&args, "--secret").unwrap_or_else(|| "local_dev_token".to_string());
    let memory_db = arg_value(&args, "--memory-db");
    let telemetry_log = arg_value(&args, "--telemetry-log");
    let player_config = arg_value(&args, "--player-config").map(PathBuf::from);
    let env_file = arg_value(&args, "--env-file")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".env.local"));
    let channels_config_path = arg_value(&args, "--channels-config")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            player_config
                .as_deref()
                .and_then(Path::parent)
                .map(|dir| dir.join("channels.json"))
                .unwrap_or_else(|| PathBuf::from("players/channels.json"))
        });
    let web_dist_dir = arg_value(&args, "--web-dist")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("web/dist"));
    let plugin_ws = arg_value(&args, "--plugin-ws");

    load_env_file(&env_file);

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let memory = match memory_db {
        Some(path) => {
            if let Some(parent) = Path::new(&path).parent()
                && !parent.as_os_str().is_empty()
            {
                let _ = std::fs::create_dir_all(parent);
            }
            PlayerMemoryStore::open(path)?
        }
        None => PlayerMemoryStore::open_in_memory()?,
    };
    let telemetry: Arc<dyn TelemetrySink> = match &telemetry_log {
        Some(path) => JsonlTelemetrySink::open(path)?,
        None => InMemoryTelemetrySink::new(),
    };

    let (slow_brain, decision_brain, resolved_proxy) =
        load_brains_from_config(player_config.as_deref());
    let channels_cfg = load_channels_config(&channels_config_path);
    let channels = MultiChannelRouter::new(channels_cfg, resolved_proxy);

    let player = PlayerRuntime::new(
        player_id,
        Arc::new(Mutex::new(memory)),
        slow_brain,
        telemetry,
        channels.clone(),
    );

    let plugin: Arc<dyn OgapPlugin> = match plugin_ws {
        Some(url) => {
            tracing::info!(%url, "connecting to external OGAP v0.2 WebSocket plugin");
            WsOgapPluginClient::connect(&url)
                .await
                .map_err(|e| format!("connect plugin failed: {} ({})", e.message, e.code))?
        }
        None => Arc::new(MockOgapPlugin::new()),
    };
    let session = SessionRuntime::connect(
        player.clone(),
        plugin,
        decision_brain.clone(),
        PlayerAuth {
            kind: PlayerAuthKind::PlayerCredentials,
            account_id: account,
            secret,
        },
        RiskGovernorConfig::default(),
    )
    .await?;

    // Always-on offline commitment scheduler (fires reminders across enabled open channels even without games)
    let commit_player = player.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(30)).await;
            let _ = commit_player.poll_due_commitments(Utc::now()).await;
        }
    });

    if mcp_mode {
        tracing::info!(
            game_id = %session.manifest.game_id,
            session_id = %session.session_id,
            "starting player-harness OGAP v0.2 MCP stdio server"
        );
        let ctx = Arc::new(mcp::McpContext { session });
        mcp::run_mcp_stdio(ctx).await?;
    } else {
        let addr: SocketAddr = bind.parse()?;
        let app = ws::router(ws::HttpState {
            session,
            channels,
            channels_config_path,
            player_config_path: player_config,
            telemetry_log_path: telemetry_log.map(PathBuf::from),
            web_dist_dir,
            live_decision_brain: Arc::new(tokio::sync::RwLock::new(decision_brain)),
        });
        let listener = tokio::net::TcpListener::bind(addr).await?;
        tracing::info!(%addr, "player-harness Web Console & Open Channel Hub listening at http://{addr}");
        axum::serve(listener, app).await?;
    }

    Ok(())
}

fn arg_value(args: &[String], key: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == key)
        .map(|w| w[1].clone())
}
