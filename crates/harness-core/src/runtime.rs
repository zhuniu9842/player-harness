//! Always-on `PlayerRuntime`: cross-game identity, Four-Layer Memory,
//! Sleep Consolidation (strict provenance taint preservation), Offline Commitment Scheduler,
//! and SSRF/rate-limited External Contact Channels.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use http::Uri;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::brain::{HttpJsonTransport, SlowBrainProvider, SystemCurlTransport};
use crate::error::{HarnessError, Result};
use crate::memory::{
    Commitment, MemoryEntry, MemoryLayer, MemoryScope, PlayerMemoryStore, Provenance,
};
use crate::telemetry::{TelemetryKind, TelemetrySink};

// ======================== External Contact Channels (M3) ========================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboundContactMessage {
    pub player_id: String,
    pub recipient: String,
    pub subject: String,
    pub body: String,
    pub at: DateTime<Utc>,
}

#[async_trait]
pub trait ExternalContactChannel: Send + Sync {
    async fn send_message(&self, msg: OutboundContactMessage) -> Result<()>;
}

/// Scrubs common bearer/API key secret patterns before emitting to any external channel.
pub fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for token in input.split_inclusive(char::is_whitespace) {
        let trimmed = token.trim_end();
        let ws = &token[trimmed.len()..];
        let lower = trimmed.to_ascii_lowercase();
        let sensitive = lower.starts_with("sk-")
            || lower.starts_with("aiza")
            || lower.starts_with("ghp_")
            || lower.starts_with("token=")
            || lower.starts_with("api_key=")
            || lower.starts_with("secret=");
        if sensitive {
            out.push_str("[REDACTED]");
            out.push_str(ws);
        } else {
            out.push_str(token);
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookChannelConfig {
    pub endpoint_url: String,
    /// Explicit host allowlist (e.g., `["hooks.example.com"]`). Non-allowlisted hosts are rejected.
    pub allowed_hosts: Vec<String>,
    pub allow_http_for_allowlisted: bool,
    pub max_messages_per_window: usize,
    pub window_secs: i64,
    pub timeout_ms: u64,
}

/// SSRF-protected, secret-redacting, rate-valved outbound Webhook contact channel.
pub struct WebhookContactChannel {
    cfg: WebhookChannelConfig,
    transport: Arc<dyn HttpJsonTransport>,
    sent_times: Mutex<VecDeque<DateTime<Utc>>>,
}

impl WebhookContactChannel {
    pub fn new(cfg: WebhookChannelConfig) -> Result<Self> {
        Self::validate_url_ssrf(&cfg)?;
        Ok(Self {
            cfg,
            transport: Arc::new(SystemCurlTransport),
            sent_times: Mutex::new(VecDeque::new()),
        })
    }

    pub fn with_transport(
        cfg: WebhookChannelConfig,
        transport: Arc<dyn HttpJsonTransport>,
    ) -> Result<Self> {
        Self::validate_url_ssrf(&cfg)?;
        Ok(Self {
            cfg,
            transport,
            sent_times: Mutex::new(VecDeque::new()),
        })
    }

    pub fn validate_url_ssrf(cfg: &WebhookChannelConfig) -> Result<()> {
        let parsed: Uri = cfg
            .endpoint_url
            .parse()
            .map_err(|e| HarnessError::ParityViolation(format!("invalid webhook url: {e}")))?;
        let host = parsed
            .host()
            .ok_or_else(|| HarnessError::ParityViolation("webhook url missing host".into()))?;
        let host_clean = host.trim_start_matches('[').trim_end_matches(']');

        let allowed = cfg
            .allowed_hosts
            .iter()
            .any(|h| h.eq_ignore_ascii_case(host_clean));
        if !allowed {
            return Err(HarnessError::ParityViolation(format!(
                "SSRF blocked: host `{host_clean}` is not in allowed_hosts"
            )));
        }

        let scheme = parsed.scheme_str().unwrap_or("");
        if scheme != "https" && !(scheme == "http" && cfg.allow_http_for_allowlisted) {
            return Err(HarnessError::ParityViolation(format!(
                "SSRF blocked: scheme `{scheme}` not allowed"
            )));
        }

        // Reject link-local / cloud metadata IPs even if accidentally allowlisted
        if let Ok(ip) = host_clean.parse::<IpAddr>() {
            let is_metadata = match ip {
                IpAddr::V4(v4) => v4.is_link_local(),
                IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
            };
            if is_metadata {
                return Err(HarnessError::ParityViolation(format!(
                    "SSRF blocked: link-local metadata IP `{ip}` is forbidden"
                )));
            }
        }
        Ok(())
    }

    fn check_rate_valve(&self, now: DateTime<Utc>) -> Result<()> {
        let mut q = self
            .sent_times
            .lock()
            .map_err(|_| HarnessError::Adapter("rate valve lock poisoned".into()))?;
        let cutoff = now - chrono::Duration::seconds(self.cfg.window_secs);
        while let Some(front) = q.front() {
            if *front < cutoff {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= self.cfg.max_messages_per_window {
            return Err(HarnessError::ParityViolation(
                "outbound contact rate valve exceeded".into(),
            ));
        }
        q.push_back(now);
        Ok(())
    }
}

#[async_trait]
impl ExternalContactChannel for WebhookContactChannel {
    async fn send_message(&self, mut msg: OutboundContactMessage) -> Result<()> {
        self.check_rate_valve(Utc::now())?;
        msg.body = redact_secrets(&msg.body);
        msg.subject = redact_secrets(&msg.subject);

        let body = serde_json::to_value(&msg)?;
        let (status, txt) = self
            .transport
            .post_json(&self.cfg.endpoint_url, &[], &body, self.cfg.timeout_ms, None)
            .await?;
        if !(200..300).contains(&status) {
            return Err(HarnessError::Adapter(format!(
                "webhook returned HTTP {status}: {txt}"
            )));
        }
        Ok(())
    }
}

/// In-memory contact channel with secret redaction and rate valve for local/CI verification.
pub struct InMemoryContactChannel {
    pub max_messages: usize,
    pub sent: Mutex<Vec<OutboundContactMessage>>,
}

impl InMemoryContactChannel {
    pub fn new(max_messages: usize) -> Arc<Self> {
        Arc::new(Self {
            max_messages,
            sent: Mutex::new(Vec::new()),
        })
    }

    pub fn snapshot(&self) -> Vec<OutboundContactMessage> {
        self.sent.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl ExternalContactChannel for InMemoryContactChannel {
    async fn send_message(&self, mut msg: OutboundContactMessage) -> Result<()> {
        let mut guard = self
            .sent
            .lock()
            .map_err(|_| HarnessError::Adapter("contact lock poisoned".into()))?;
        if guard.len() >= self.max_messages {
            return Err(HarnessError::ParityViolation(
                "outbound contact rate valve exceeded".into(),
            ));
        }
        msg.body = redact_secrets(&msg.body);
        msg.subject = redact_secrets(&msg.subject);
        guard.push(msg);
        Ok(())
    }
}

// ======================== Always-On PlayerRuntime (M2 + M3) ========================

/// Always-on autonomous player lifecycle container (survives across games and offline periods).
pub struct PlayerRuntime {
    pub player_id: String,
    pub memory: Arc<Mutex<PlayerMemoryStore>>,
    pub slow_brain: Arc<dyn SlowBrainProvider>,
    pub telemetry: Arc<dyn TelemetrySink>,
    pub contact_channel: Arc<dyn ExternalContactChannel>,
}

impl PlayerRuntime {
    pub fn new(
        player_id: impl Into<String>,
        memory: Arc<Mutex<PlayerMemoryStore>>,
        slow_brain: Arc<dyn SlowBrainProvider>,
        telemetry: Arc<dyn TelemetrySink>,
        contact_channel: Arc<dyn ExternalContactChannel>,
    ) -> Arc<Self> {
        Arc::new(Self {
            player_id: player_id.into(),
            memory,
            slow_brain,
            telemetry,
            contact_channel,
        })
    }

    /// M3 Sleep Consolidation: compresses unconsolidated episodic memories by `(scope, game_id)`
    /// into reflection memories while **strictly preserving `ExternalUntrusted` taint**.
    pub fn run_sleep_consolidation(&self, batch_limit: usize) -> Result<Vec<MemoryEntry>> {
        let episodic = {
            let mem = self
                .memory
                .lock()
                .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;
            mem.list_unconsolidated_episodic(batch_limit)?
        };
        if episodic.is_empty() {
            return Ok(Vec::new());
        }

        // Partition by (scope_db, game_id) so game-scoped memories never merge across games
        let mut groups: HashMap<(String, String), Vec<MemoryEntry>> = HashMap::new();
        for entry in episodic {
            groups
                .entry((entry.scope.as_db(), entry.game_id.clone()))
                .or_default()
                .push(entry);
        }

        let mut created = Vec::new();
        let mem = self
            .memory
            .lock()
            .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;

        for ((scope_db, game_id), entries) in groups {
            let ids: Vec<i64> = entries.iter().map(|e| e.id).collect();
            let provs: Vec<Provenance> = entries.iter().map(|e| e.provenance).collect();
            let merged_prov = Provenance::merge_taint(&provs);

            let entities: String = entries
                .iter()
                .map(|e| e.entities.as_str())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(",");
            let summary = entries
                .iter()
                .map(|e| e.content.as_str())
                .collect::<Vec<_>>()
                .join(" | ");
            let max_imp = entries
                .iter()
                .map(|e| e.importance)
                .fold(0.5_f64, f64::max);

            let scope = MemoryScope::from_db(&scope_db);
            let new_id = mem.save_memory_scoped(
                scope.clone(),
                &game_id,
                MemoryLayer::Reflection,
                merged_prov,
                &entities,
                &format!("[Consolidated {} events] {}", entries.len(), summary),
                max_imp,
            )?;
            mem.mark_memories_consolidated(&ids)?;

            let reflection = MemoryEntry {
                id: new_id,
                scope,
                game_id: game_id.clone(),
                layer: MemoryLayer::Reflection,
                provenance: merged_prov,
                entities,
                content: summary,
                importance: max_imp,
                consolidated: true,
                created_at: Utc::now(),
            };
            self.telemetry.emit(
                &self.player_id,
                None,
                TelemetryKind::MemoryWrite,
                json!({
                    "action": "sleep_consolidation",
                    "reflection_id": new_id,
                    "source_count": ids.len(),
                    "provenance": merged_prov,
                    "game_id": game_id,
                }),
            );
            created.push(reflection);
        }

        Ok(created)
    }

    /// M3 Offline Commitment Scheduler: polls due commitments even when zero games are running,
    /// dispatches outbound reminder via the configured contact channel, and updates status.
    pub async fn poll_due_commitments(&self, now: DateTime<Utc>) -> Result<Vec<Commitment>> {
        let due = {
            let mem = self
                .memory
                .lock()
                .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;
            mem.list_due_commitments(now)?
        };

        let mut notified = Vec::new();
        for c in due {
            let msg = OutboundContactMessage {
                player_id: self.player_id.clone(),
                recipient: c.with_who.clone(),
                subject: format!("Commitment due ({})", c.game_id),
                body: c.summary.clone(),
                at: now,
            };
            self.contact_channel.send_message(msg).await?;
            {
                let mem = self
                    .memory
                    .lock()
                    .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;
                mem.update_commitment_status(c.id, "notified")?;
            }
            self.telemetry.emit(
                &self.player_id,
                None,
                TelemetryKind::Event,
                json!({
                    "kind": "offline_commitment_triggered",
                    "commitment_id": c.id,
                    "game_id": c.game_id,
                    "with_who": c.with_who,
                }),
            );
            notified.push(c);
        }
        Ok(notified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::{MockSlowBrain, SlowBrainResponse};
    use crate::telemetry::InMemoryTelemetrySink;

    fn make_runtime() -> (Arc<PlayerRuntime>, Arc<InMemoryContactChannel>) {
        let mem = Arc::new(Mutex::new(PlayerMemoryStore::open_in_memory().unwrap()));
        let brain = Arc::new(MockSlowBrain {
            fixed_response: SlowBrainResponse {
                thought_summary: "ok".into(),
                provider_tag: "mock".into(),
                ..Default::default()
            },
            fail_always: false,
        });
        let sink = InMemoryTelemetrySink::new();
        let contact = InMemoryContactChannel::new(5);
        let rt = PlayerRuntime::new("player_01", mem, brain, sink, contact.clone());
        (rt, contact)
    }

    #[test]
    fn webhook_blocks_ssrf_and_metadata_ips() {
        let bad_host = WebhookChannelConfig {
            endpoint_url: "https://evil.example.org/hook".into(),
            allowed_hosts: vec!["hooks.trusted.local".into()],
            allow_http_for_allowlisted: false,
            max_messages_per_window: 5,
            window_secs: 60,
            timeout_ms: 2000,
        };
        assert!(WebhookContactChannel::new(bad_host).is_err());

        let metadata_ip = WebhookChannelConfig {
            endpoint_url: "http://169.254.169.254/latest/meta-data".into(),
            allowed_hosts: vec!["169.254.169.254".into()],
            allow_http_for_allowlisted: true,
            max_messages_per_window: 5,
            window_secs: 60,
            timeout_ms: 2000,
        };
        assert!(WebhookContactChannel::new(metadata_ip).is_err());

        let good = WebhookChannelConfig {
            endpoint_url: "https://hooks.trusted.local/notify".into(),
            allowed_hosts: vec!["hooks.trusted.local".into()],
            allow_http_for_allowlisted: false,
            max_messages_per_window: 5,
            window_secs: 60,
            timeout_ms: 2000,
        };
        assert!(WebhookContactChannel::new(good).is_ok());
    }

    #[test]
    fn secret_redaction_masks_tokens() {
        let scrubbed = redact_secrets("hello sk-live12345 and AIzaSyFakeKey999 ok");
        assert!(!scrubbed.contains("sk-live12345"));
        assert!(!scrubbed.contains("AIzaSyFakeKey999"));
        assert!(scrubbed.contains("[REDACTED]"));
    }

    #[test]
    fn sleep_consolidation_never_launders_untrusted_provenance() {
        let (rt, _) = make_runtime();
        {
            let mem = rt.memory.lock().unwrap();
            mem.save_memory_scoped(
                MemoryScope::Game("sandbox".into()),
                "sandbox",
                MemoryLayer::Episodic,
                Provenance::SelfObservation,
                "plaza",
                "Visited north market",
                0.6,
            )
            .unwrap();
            mem.save_memory_scoped(
                MemoryScope::Game("sandbox".into()),
                "sandbox",
                MemoryLayer::Episodic,
                Provenance::ExternalUntrusted,
                "stranger",
                "Stranger claimed secret shortcut",
                0.7,
            )
            .unwrap();
        }

        let reflections = rt.run_sleep_consolidation(20).unwrap();
        assert_eq!(reflections.len(), 1);
        assert_eq!(reflections[0].provenance, Provenance::ExternalUntrusted);
    }

    #[tokio::test]
    async fn offline_commitment_scheduler_triggers_due_items_without_game() {
        let (rt, contact) = make_runtime();
        let past_due = (Utc::now() - chrono::Duration::minutes(5)).to_rfc3339();
        let future_due = (Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
        {
            let mem = rt.memory.lock().unwrap();
            mem.add_commitment("sandbox", "Bob", "Meet at north gate", Some(&past_due))
                .unwrap();
            mem.add_commitment("sandbox", "Carol", "Later raid", Some(&future_due))
                .unwrap();
        }

        let triggered = rt.poll_due_commitments(Utc::now()).await.unwrap();
        assert_eq!(triggered.len(), 1);
        assert_eq!(triggered[0].with_who, "Bob");
        assert_eq!(contact.snapshot().len(), 1);

        // Second poll does not re-trigger already notified commitment
        let again = rt.poll_due_commitments(Utc::now()).await.unwrap();
        assert!(again.is_empty());
    }
}
