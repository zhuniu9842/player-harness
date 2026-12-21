//! OGAP v0.2 Conformance Verification CLI (`ogap-verify`).

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use ogap_protocol::{MockOgapPlugin, spawn_plugin_ws_server};
use ogap_verify::verify_ws_endpoint;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut ws_url: Option<String> = None;
    let mut account_id = "ogap_verifier".to_string();
    let mut secret = "ogap_verify_secret".to_string();
    let mut json_output = false;
    let mut self_test = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--ws" if i + 1 < args.len() => {
                ws_url = Some(args[i + 1].clone());
                i += 2;
            }
            "--account" if i + 1 < args.len() => {
                account_id = args[i + 1].clone();
                i += 2;
            }
            "--secret" if i + 1 < args.len() => {
                secret = args[i + 1].clone();
                i += 2;
            }
            "--json" => {
                json_output = true;
                i += 1;
            }
            "--self-test" => {
                self_test = true;
                i += 1;
            }
            "--help" | "-h" => {
                eprintln!(
                    "Usage: ogap-verify [--self-test | --ws ws://host:port] [--account ID] [--secret SEC] [--json]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    let (report, srv_handle) = match ws_url {
        Some(url) if !self_test => {
            let rep = verify_ws_endpoint(&url, &account_id, &secret, None).await;
            (rep, None)
        }
        _ => {
            let plugin = Arc::new(MockOgapPlugin::new());
            let addr: SocketAddr = "127.0.0.1:0".parse().expect("valid loopback addr");
            let (bound, srv) = match spawn_plugin_ws_server(plugin.clone(), addr).await {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("Failed to bind local self-test WS server: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let url = format!("ws://{bound}");
            let rep = verify_ws_endpoint(&url, &account_id, &secret, Some(plugin)).await;
            (rep, Some(srv))
        }
    };

    if let Some(h) = srv_handle {
        h.abort();
    }

    if json_output {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
        );
    } else {
        println!(
            "OGAP v{} Conformance Report — target: {}",
            report.protocol_ver, report.target
        );
        for c in &report.checks {
            let tag = if c.passed { "PASS" } else { "FAIL" };
            println!("  [{tag}] {}: {}", c.name, c.detail);
        }
        println!(
            "Summary: {}/{} passed",
            report.passed_count, report.total_count
        );
    }

    if report.all_passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
