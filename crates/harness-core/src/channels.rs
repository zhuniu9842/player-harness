//! Universal Open-Access Bidirectional Chat Channels (Phase 1 Closure).
//!
//! Supports all major open-protocol external IM & messaging platforms alongside the
//! built-in zero-config Web Console DM room:
//!   1. `web_dm`          — Built-in Web Console bidirectional chat room
//!   2. `telegram`        — Telegram Bot API (`sendMessage` + Update webhook)
//!   3. `discord`         — Discord Bot / Webhook API
//!   4. `feishu`          — Feishu / Lark Open Bot Webhook + Event v2 (`url_verification`)
//!   5. `dingtalk`        — DingTalk Robot Webhook + Outgoing callback
//!   6. `wecom`           — Enterprise WeChat (WeCom) Group Bot Webhook + Callback
//!   7. `slack`           — Slack Incoming Webhook / `chat.postMessage` + Events API (`url_verification`)
//!   8. `qq_onebot`       — QQ / OneBot v11 standard HTTP API & event webhook
//!   9. `generic_webhook` — Universal bidirectional JSON webhook (Matrix/n8n/custom IM)
//!
//! Security invariants:
//! - Every outbound HTTP call enforces SSRF host allowlisting, blocks link-local metadata IPs,
//!   redacts secret tokens, and applies a per-channel sliding-window rate valve.
//! - Every inbound message is tagged `Provenance::ExternalUntrusted` and fenced inside
//!   `<UNTRUSTED_PLAYER_DATA>` before reaching the Slow Brain.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::brain::{
    HttpJsonTransport, KeepAliveHttpTransport, SlowBrainRequest, UntrustedSnippet,
};
use crate::error::{HarnessError, Result};
use crate::memory::{ChatMessage, MemoryLayer, MemoryScope, Provenance};
use crate::runtime::{
    ExternalContactChannel, OutboundContactMessage, PlayerRuntime, WebhookChannelConfig,
    WebhookContactChannel, redact_secrets,
};
use crate::telemetry::TelemetryKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    WebDm,
    Telegram,
    Discord,
    Feishu,
    Dingtalk,
    Wecom,
    Slack,
    QqOnebot,
    GenericWebhook,
}

impl ChannelKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::WebDm => "web_dm",
            Self::Telegram => "telegram",
            Self::Discord => "discord",
            Self::Feishu => "feishu",
            Self::Dingtalk => "dingtalk",
            Self::Wecom => "wecom",
            Self::Slack => "slack",
            Self::QqOnebot => "qq_onebot",
            Self::GenericWebhook => "generic_webhook",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "web_dm" | "web" | "dm" => Some(Self::WebDm),
            "telegram" | "tg" => Some(Self::Telegram),
            "discord" => Some(Self::Discord),
            "feishu" | "lark" => Some(Self::Feishu),
            "dingtalk" | "ding" => Some(Self::Dingtalk),
            "wecom" | "wechat_work" | "qywx" => Some(Self::Wecom),
            "slack" => Some(Self::Slack),
            "qq_onebot" | "onebot" | "qq" => Some(Self::QqOnebot),
            "generic_webhook" | "webhook" => Some(Self::GenericWebhook),
            _ => None,
        }
    }

    pub fn all() -> &'static [ChannelKind] {
        &[
            Self::WebDm,
            Self::Telegram,
            Self::Discord,
            Self::Feishu,
            Self::Dingtalk,
            Self::Wecom,
            Self::Slack,
            Self::QqOnebot,
            Self::GenericWebhook,
        ]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelEntryConfig {
    pub kind: ChannelKind,
    #[serde(default)]
    pub enabled: bool,
    pub display_name: String,
    #[serde(default)]
    pub endpoint_url: String,
    #[serde(default)]
    pub token_env: String,
    #[serde(default)]
    pub secret_env: String,
    /// Optional default chat_id / group_id / channel_id for outbound delivery.
    #[serde(default)]
    pub default_target: String,
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    #[serde(default)]
    pub allow_http_for_allowlisted: bool,
    #[serde(default = "default_rate_max")]
    pub max_messages_per_window: usize,
    #[serde(default = "default_rate_window")]
    pub window_secs: i64,
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_url: Option<String>,
    #[serde(default = "default_auto_reply")]
    pub auto_reply: bool,
}

fn default_rate_max() -> usize {
    20
}
fn default_rate_window() -> i64 {
    60
}
fn default_timeout_ms() -> u64 {
    8000
}
fn default_auto_reply() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelsConfig {
    pub channels: Vec<ChannelEntryConfig>,
}

impl Default for ChannelsConfig {
    fn default() -> Self {
        Self {
            channels: vec![
                ChannelEntryConfig {
                    kind: ChannelKind::WebDm,
                    enabled: true,
                    display_name: "Web Console DM".into(),
                    endpoint_url: String::new(),
                    token_env: String::new(),
                    secret_env: String::new(),
                    default_target: "owner".into(),
                    allowed_hosts: vec![],
                    allow_http_for_allowlisted: false,
                    max_messages_per_window: 120,
                    window_secs: 60,
                    timeout_ms: 4000,
                    proxy_url: None,
                    auto_reply: true,
                },
                ChannelEntryConfig {
                    kind: ChannelKind::Telegram,
                    enabled: false,
                    display_name: "Telegram Bot".into(),
                    endpoint_url: "https://api.telegram.org/bot{TOKEN}/sendMessage".into(),
                    token_env: "TELEGRAM_BOT_TOKEN".into(),
                    secret_env: "TELEGRAM_WEBHOOK_SECRET".into(),
                    default_target: String::new(),
                    allowed_hosts: vec!["api.telegram.org".into()],
                    allow_http_for_allowlisted: false,
                    max_messages_per_window: 20,
                    window_secs: 60,
                    timeout_ms: 8000,
                    proxy_url: None,
                    auto_reply: true,
                },
                ChannelEntryConfig {
                    kind: ChannelKind::Discord,
                    enabled: false,
                    display_name: "Discord Bot / Webhook".into(),
                    endpoint_url: String::new(),
                    token_env: "DISCORD_BOT_TOKEN".into(),
                    secret_env: "DISCORD_WEBHOOK_SECRET".into(),
                    default_target: String::new(),
                    allowed_hosts: vec!["discord.com".into(), "discordapp.com".into()],
                    allow_http_for_allowlisted: false,
                    max_messages_per_window: 20,
                    window_secs: 60,
                    timeout_ms: 8000,
                    proxy_url: None,
                    auto_reply: true,
                },
                ChannelEntryConfig {
                    kind: ChannelKind::Feishu,
                    enabled: false,
                    display_name: "Feishu / Lark".into(),
                    endpoint_url: String::new(),
                    token_env: "FEISHU_BOT_TOKEN".into(),
                    secret_env: "FEISHU_VERIFICATION_TOKEN".into(),
                    default_target: String::new(),
                    allowed_hosts: vec!["open.feishu.cn".into(), "open.larksuite.com".into()],
                    allow_http_for_allowlisted: false,
                    max_messages_per_window: 20,
                    window_secs: 60,
                    timeout_ms: 8000,
                    proxy_url: None,
                    auto_reply: true,
                },
                ChannelEntryConfig {
                    kind: ChannelKind::Dingtalk,
                    enabled: false,
                    display_name: "DingTalk Robot".into(),
                    endpoint_url: String::new(),
                    token_env: "DINGTALK_ACCESS_TOKEN".into(),
                    secret_env: "DINGTALK_SIGN_SECRET".into(),
                    default_target: String::new(),
                    allowed_hosts: vec!["oapi.dingtalk.com".into()],
                    allow_http_for_allowlisted: false,
                    max_messages_per_window: 20,
                    window_secs: 60,
                    timeout_ms: 8000,
                    proxy_url: None,
                    auto_reply: true,
                },
                ChannelEntryConfig {
                    kind: ChannelKind::Wecom,
                    enabled: false,
                    display_name: "WeCom (Enterprise WeChat)".into(),
                    endpoint_url: String::new(),
                    token_env: "WECOM_BOT_KEY".into(),
                    secret_env: "WECOM_WEBHOOK_SECRET".into(),
                    default_target: String::new(),
                    allowed_hosts: vec!["qyapi.weixin.qq.com".into()],
                    allow_http_for_allowlisted: false,
                    max_messages_per_window: 20,
                    window_secs: 60,
                    timeout_ms: 8000,
                    proxy_url: None,
                    auto_reply: true,
                },
                ChannelEntryConfig {
                    kind: ChannelKind::Slack,
                    enabled: false,
                    display_name: "Slack Events / Webhook".into(),
                    endpoint_url: String::new(),
                    token_env: "SLACK_BOT_TOKEN".into(),
                    secret_env: "SLACK_SIGNING_SECRET".into(),
                    default_target: String::new(),
                    allowed_hosts: vec!["hooks.slack.com".into(), "slack.com".into()],
                    allow_http_for_allowlisted: false,
                    max_messages_per_window: 20,
                    window_secs: 60,
                    timeout_ms: 8000,
                    proxy_url: None,
                    auto_reply: true,
                },
                ChannelEntryConfig {
                    kind: ChannelKind::QqOnebot,
                    enabled: false,
                    display_name: "QQ / OneBot v11".into(),
                    endpoint_url: "http://127.0.0.1:5700/send_private_msg".into(),
                    token_env: "ONEBOT_ACCESS_TOKEN".into(),
                    secret_env: "ONEBOT_WEBHOOK_SECRET".into(),
                    default_target: String::new(),
                    allowed_hosts: vec!["127.0.0.1".into(), "localhost".into()],
                    allow_http_for_allowlisted: true,
                    max_messages_per_window: 20,
                    window_secs: 60,
                    timeout_ms: 8000,
                    proxy_url: None,
                    auto_reply: true,
                },
                ChannelEntryConfig {
                    kind: ChannelKind::GenericWebhook,
                    enabled: false,
                    display_name: "Generic Bidirectional Webhook".into(),
                    endpoint_url: String::new(),
                    token_env: "CUSTOM_WEBHOOK_TOKEN".into(),
                    secret_env: "CUSTOM_WEBHOOK_SECRET".into(),
                    default_target: String::new(),
                    allowed_hosts: vec![],
                    allow_http_for_allowlisted: false,
                    max_messages_per_window: 20,
                    window_secs: 60,
                    timeout_ms: 8000,
                    proxy_url: None,
                    auto_reply: true,
                },
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InboundChatMessage {
    pub channel: ChannelKind,
    pub peer_id: String,
    pub peer_name: String,
    pub text: String,
    /// Optional target ID to reply to (e.g., Telegram chat_id, QQ user_id/group_id, Slack channel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_target: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InboundParseResult {
    /// Platform URL verification handshake (e.g., Feishu / Slack challenge).
    Challenge(Value),
    /// Normal inbound human message.
    Message(InboundChatMessage),
    /// Ignorable event (e.g., bot echo, status ping).
    Ignored,
}

/// Parses native inbound webhook JSON for all 9 open-access chat channels.
pub fn parse_inbound_payload(kind: ChannelKind, payload: &Value) -> Result<InboundParseResult> {
    match kind {
        ChannelKind::WebDm => {
            let text = payload["text"]
                .as_str()
                .or_else(|| payload["message"].as_str())
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                return Ok(InboundParseResult::Ignored);
            }
            let peer_id = payload["peer_id"]
                .as_str()
                .unwrap_or("owner")
                .to_string();
            let peer_name = payload["peer_name"]
                .as_str()
                .unwrap_or("Human Player")
                .to_string();
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id: peer_id.clone(),
                peer_name,
                text: text.to_string(),
                reply_target: Some(peer_id),
            }))
        }
        ChannelKind::Telegram => {
            let msg = &payload["message"];
            let Some(text) = msg["text"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                return Ok(InboundParseResult::Ignored);
            };
            let chat_id = msg["chat"]["id"]
                .as_i64()
                .map(|v| v.to_string())
                .or_else(|| msg["chat"]["id"].as_str().map(str::to_string))
                .unwrap_or_else(|| "unknown".into());
            let peer_name = msg["from"]["username"]
                .as_str()
                .or_else(|| msg["from"]["first_name"].as_str())
                .unwrap_or("TelegramUser")
                .to_string();
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id: chat_id.clone(),
                peer_name,
                text: text.to_string(),
                reply_target: Some(chat_id),
            }))
        }
        ChannelKind::Discord => {
            if payload["author"]["bot"].as_bool() == Some(true) {
                return Ok(InboundParseResult::Ignored);
            }
            let text = payload["content"]
                .as_str()
                .or_else(|| payload["text"].as_str())
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                return Ok(InboundParseResult::Ignored);
            }
            let peer_id = payload["author"]["id"]
                .as_str()
                .unwrap_or("discord_user")
                .to_string();
            let peer_name = payload["author"]["username"]
                .as_str()
                .unwrap_or("DiscordUser")
                .to_string();
            let reply_target = payload["channel_id"].as_str().map(str::to_string);
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id,
                peer_name,
                text: text.to_string(),
                reply_target,
            }))
        }
        ChannelKind::Feishu => {
            // Feishu / Lark Event v2 URL verification challenge
            if let Some(ch) = payload["challenge"].as_str() {
                return Ok(InboundParseResult::Challenge(json!({ "challenge": ch })));
            }
            let raw_content = payload["event"]["message"]["content"]
                .as_str()
                .or_else(|| payload["text"].as_str())
                .unwrap_or("");
            let text = serde_json::from_str::<Value>(raw_content)
                .ok()
                .and_then(|v| v["text"].as_str().map(str::to_string))
                .unwrap_or_else(|| raw_content.to_string());
            let text = text.trim();
            if text.is_empty() {
                return Ok(InboundParseResult::Ignored);
            }
            let peer_id = payload["event"]["sender"]["sender_id"]["open_id"]
                .as_str()
                .or_else(|| payload["sender_id"].as_str())
                .unwrap_or("feishu_user")
                .to_string();
            let peer_name = payload["event"]["sender"]["sender_id"]["user_id"]
                .as_str()
                .or_else(|| payload["sender_name"].as_str())
                .unwrap_or("FeishuUser")
                .to_string();
            let reply_target = payload["event"]["message"]["chat_id"]
                .as_str()
                .map(str::to_string);
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id,
                peer_name,
                text: text.to_string(),
                reply_target,
            }))
        }
        ChannelKind::Dingtalk => {
            let text = payload["text"]["content"]
                .as_str()
                .or_else(|| payload["text"].as_str())
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                return Ok(InboundParseResult::Ignored);
            }
            let peer_id = payload["senderStaffId"]
                .as_str()
                .or_else(|| payload["senderId"].as_str())
                .unwrap_or("dingtalk_user")
                .to_string();
            let peer_name = payload["senderNick"]
                .as_str()
                .unwrap_or("DingTalkUser")
                .to_string();
            let reply_target = payload["conversationId"].as_str().map(str::to_string);
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id,
                peer_name,
                text: text.to_string(),
                reply_target,
            }))
        }
        ChannelKind::Wecom => {
            let text = payload["text"]["content"]
                .as_str()
                .or_else(|| payload["Content"].as_str())
                .or_else(|| payload["text"].as_str())
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                return Ok(InboundParseResult::Ignored);
            }
            let peer_id = payload["FromUserName"]
                .as_str()
                .or_else(|| payload["sender_id"].as_str())
                .unwrap_or("wecom_user")
                .to_string();
            let peer_name = payload["sender_name"]
                .as_str()
                .unwrap_or(&peer_id)
                .to_string();
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id: peer_id.clone(),
                peer_name,
                text: text.to_string(),
                reply_target: Some(peer_id),
            }))
        }
        ChannelKind::Slack => {
            if payload["type"].as_str() == Some("url_verification")
                && let Some(ch) = payload["challenge"].as_str()
            {
                return Ok(InboundParseResult::Challenge(json!({ "challenge": ch })));
            }
            let ev = &payload["event"];
            if ev["bot_id"].is_string() {
                return Ok(InboundParseResult::Ignored);
            }
            let text = ev["text"]
                .as_str()
                .or_else(|| payload["text"].as_str())
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                return Ok(InboundParseResult::Ignored);
            }
            let peer_id = ev["user"].as_str().unwrap_or("slack_user").to_string();
            let reply_target = ev["channel"].as_str().map(str::to_string);
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id: peer_id.clone(),
                peer_name: peer_id,
                text: text.to_string(),
                reply_target,
            }))
        }
        ChannelKind::QqOnebot => {
            if payload["post_type"].as_str().is_some_and(|p| p != "message") {
                return Ok(InboundParseResult::Ignored);
            }
            let text = payload["raw_message"]
                .as_str()
                .or_else(|| payload["message"].as_str())
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                return Ok(InboundParseResult::Ignored);
            }
            let user_id = payload["user_id"]
                .as_i64()
                .map(|v| v.to_string())
                .or_else(|| payload["user_id"].as_str().map(str::to_string))
                .unwrap_or_else(|| "qq_user".into());
            let peer_name = payload["sender"]["card"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| payload["sender"]["nickname"].as_str())
                .unwrap_or(&user_id)
                .to_string();
            let reply_target = payload["group_id"]
                .as_i64()
                .map(|g| format!("group:{g}"))
                .or(Some(user_id.clone()));
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id: user_id,
                peer_name,
                text: text.to_string(),
                reply_target,
            }))
        }
        ChannelKind::GenericWebhook => {
            let text = payload["text"]
                .as_str()
                .or_else(|| payload["body"].as_str())
                .or_else(|| payload["message"].as_str())
                .unwrap_or("")
                .trim();
            if text.is_empty() {
                return Ok(InboundParseResult::Ignored);
            }
            let peer_id = payload["sender_id"]
                .as_str()
                .or_else(|| payload["peer_id"].as_str())
                .unwrap_or("webhook_peer")
                .to_string();
            let peer_name = payload["sender_name"]
                .as_str()
                .or_else(|| payload["peer_name"].as_str())
                .unwrap_or(&peer_id)
                .to_string();
            let reply_target = payload["reply_to"].as_str().map(str::to_string);
            Ok(InboundParseResult::Message(InboundChatMessage {
                channel: kind,
                peer_id,
                peer_name,
                text: text.to_string(),
                reply_target,
            }))
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OfflineChatExchange {
    pub inbound: ChatMessage,
    pub outbound: Option<ChatMessage>,
    pub commitments_created: usize,
    pub memories_saved: usize,
    pub contacts_updated: usize,
    pub external_delivered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_note: Option<String>,
}

/// Multi-channel bidirectional router implementing `ExternalContactChannel`.
pub struct MultiChannelRouter {
    config: Mutex<ChannelsConfig>,
    transport: Arc<dyn HttpJsonTransport>,
    rate_windows: Mutex<HashMap<ChannelKind, VecDeque<DateTime<Utc>>>>,
}

impl MultiChannelRouter {
    pub fn new(config: ChannelsConfig, default_proxy: Option<String>) -> Arc<Self> {
        Arc::new(Self {
            config: Mutex::new(config),
            transport: Arc::new(KeepAliveHttpTransport::new(default_proxy)),
            rate_windows: Mutex::new(HashMap::new()),
        })
    }

    pub fn with_transport(
        config: ChannelsConfig,
        transport: Arc<dyn HttpJsonTransport>,
    ) -> Arc<Self> {
        Arc::new(Self {
            config: Mutex::new(config),
            transport,
            rate_windows: Mutex::new(HashMap::new()),
        })
    }

    pub fn get_config(&self) -> ChannelsConfig {
        self.config
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default()
    }

    pub fn set_config(&self, next: ChannelsConfig) {
        if let Ok(mut guard) = self.config.lock() {
            *guard = next;
        }
    }

    pub fn entry_for(&self, kind: ChannelKind) -> Option<ChannelEntryConfig> {
        self.config
            .lock()
            .ok()
            .and_then(|c| c.channels.iter().find(|e| e.kind == kind).cloned())
    }

    fn check_rate_valve(&self, entry: &ChannelEntryConfig) -> Result<()> {
        let now = Utc::now();
        let mut map = self
            .rate_windows
            .lock()
            .map_err(|_| HarnessError::Adapter("channel rate lock poisoned".into()))?;
        let q = map.entry(entry.kind).or_default();
        let cutoff = now - chrono::Duration::seconds(entry.window_secs.max(1));
        while let Some(front) = q.front() {
            if *front < cutoff {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= entry.max_messages_per_window.max(1) {
            return Err(HarnessError::ParityViolation(format!(
                "channel `{}` rate valve exceeded",
                entry.kind.as_str()
            )));
        }
        q.push_back(now);
        Ok(())
    }

    /// Dispatches an outbound message formatted specifically for the target open chat protocol,
    /// after enforcing SSRF validation, secret redaction, and rate limiting.
    pub async fn send_via_channel(
        &self,
        kind: ChannelKind,
        target: Option<&str>,
        text: &str,
    ) -> Result<()> {
        if kind == ChannelKind::WebDm {
            return Ok(()); // Web DM is persisted directly in SQLite & streamed over WS
        }
        let entry = self.entry_for(kind).ok_or_else(|| {
            HarnessError::Adapter(format!("channel `{}` not configured", kind.as_str()))
        })?;
        if !entry.enabled {
            return Err(HarnessError::Adapter(format!(
                "channel `{}` is disabled",
                kind.as_str()
            )));
        }
        if entry.endpoint_url.trim().is_empty() {
            return Err(HarnessError::Adapter(format!(
                "channel `{}` has empty endpoint_url",
                kind.as_str()
            )));
        }

        self.check_rate_valve(&entry)?;

        let token = if !entry.token_env.trim().is_empty() {
            std::env::var(entry.token_env.trim()).unwrap_or_default()
        } else {
            String::new()
        };
        let resolved_url = entry.endpoint_url.replace("{TOKEN}", &token);

        // Enforce SSRF host allowlist & metadata IP blocking
        let ssrf_cfg = WebhookChannelConfig {
            endpoint_url: resolved_url.clone(),
            allowed_hosts: entry.allowed_hosts.clone(),
            allow_http_for_allowlisted: entry.allow_http_for_allowlisted,
            max_messages_per_window: entry.max_messages_per_window,
            window_secs: entry.window_secs,
            timeout_ms: entry.timeout_ms,
        };
        WebhookContactChannel::validate_url_ssrf(&ssrf_cfg)?;

        let clean_text = redact_secrets(text);
        let dest = target
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&entry.default_target);

        let mut headers: Vec<(String, String)> = Vec::new();
        let body = match kind {
            ChannelKind::Telegram => json!({
                "chat_id": dest,
                "text": clean_text,
            }),
            ChannelKind::Discord => {
                if !token.is_empty() && !resolved_url.contains("/webhooks/") {
                    headers.push(("Authorization".into(), format!("Bot {token}")));
                }
                json!({ "content": clean_text })
            }
            ChannelKind::Feishu => {
                if !token.is_empty() && !resolved_url.contains("/bot/v2/hook/") {
                    headers.push(("Authorization".into(), format!("Bearer {token}")));
                }
                json!({
                    "msg_type": "text",
                    "content": { "text": clean_text }
                })
            }
            ChannelKind::Dingtalk => json!({
                "msgtype": "text",
                "text": { "content": clean_text }
            }),
            ChannelKind::Wecom => json!({
                "msgtype": "text",
                "text": { "content": clean_text }
            }),
            ChannelKind::Slack => {
                if !token.is_empty() && !resolved_url.contains("hooks.slack.com") {
                    headers.push(("Authorization".into(), format!("Bearer {token}")));
                }
                if dest.is_empty() {
                    json!({ "text": clean_text })
                } else {
                    json!({ "channel": dest, "text": clean_text })
                }
            }
            ChannelKind::QqOnebot => {
                if !token.is_empty() {
                    headers.push(("Authorization".into(), format!("Bearer {token}")));
                }
                if let Some(gid) = dest.strip_prefix("group:") {
                    json!({
                        "group_id": gid.parse::<i64>().unwrap_or(0),
                        "message": clean_text,
                    })
                } else {
                    json!({
                        "user_id": dest.parse::<i64>().unwrap_or(0),
                        "message": clean_text,
                    })
                }
            }
            ChannelKind::GenericWebhook => {
                if !token.is_empty() {
                    headers.push(("Authorization".into(), format!("Bearer {token}")));
                }
                json!({
                    "target": dest,
                    "text": clean_text,
                    "at": Utc::now().to_rfc3339(),
                })
            }
            ChannelKind::WebDm => Value::Null,
        };

        let (status, resp_txt) = self
            .transport
            .post_json(
                &resolved_url,
                &headers,
                &body,
                entry.timeout_ms,
                entry.proxy_url.as_deref(),
            )
            .await?;
        if !(200..300).contains(&status) {
            return Err(HarnessError::Adapter(format!(
                "channel `{}` HTTP {status}: {resp_txt}",
                kind.as_str()
            )));
        }
        Ok(())
    }

    /// End-to-end bidirectional offline chat handler:
    /// Inbound -> SQLite (`ExternalUntrusted`) -> Dynamic Memory Recall -> Slow Brain ->
    /// Persist Memories/Commitments/Contacts -> Outbound Reply -> Telemetry.
    pub async fn handle_inbound(
        &self,
        player: &Arc<PlayerRuntime>,
        active_game_id: Option<&str>,
        inbound: InboundChatMessage,
    ) -> Result<OfflineChatExchange> {
        let ch_str = inbound.channel.as_str();
        let stored_in = {
            let mem = player
                .memory
                .lock()
                .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;
            mem.append_chat_message(
                ch_str,
                &inbound.peer_id,
                &inbound.peer_name,
                "inbound",
                &inbound.text,
                None,
                Provenance::ExternalUntrusted,
            )?
        };

        player.telemetry.emit(
            &player.player_id,
            None,
            TelemetryKind::Event,
            json!({
                "kind": "offline_chat_inbound",
                "channel": ch_str,
                "peer_name": inbound.peer_name,
                "message_id": stored_in.id,
            }),
        );

        // Dynamic memory recall using sender name & message text + open commitments + recent chat
        let (memories, open_commitments, recent_chat) = {
            let mem = player
                .memory
                .lock()
                .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;
            let mut recalled = mem
                .recall_memories_scoped(&inbound.peer_name, active_game_id, 5)
                .unwrap_or_default();
            let text_hits = mem
                .recall_memories_scoped(&inbound.text, active_game_id, 5)
                .unwrap_or_default();
            for h in text_hits {
                if !recalled.iter().any(|x| x.id == h.id) {
                    recalled.push(h);
                }
            }
            if recalled.is_empty() {
                recalled = mem.list_recent_memories(6).unwrap_or_default();
            }
            let comms = mem.list_open_commitments().unwrap_or_default();
            let history = mem.list_chat_messages(Some(ch_str), 12).unwrap_or_default();
            (recalled, comms, history)
        };

        let auto_reply = self
            .entry_for(inbound.channel)
            .map(|e| e.auto_reply)
            .unwrap_or(true);
        if !auto_reply {
            return Ok(OfflineChatExchange {
                inbound: stored_in,
                outbound: None,
                commitments_created: 0,
                memories_saved: 0,
                contacts_updated: 0,
                external_delivered: false,
                delivery_note: Some("auto_reply disabled for channel".into()),
            });
        }

        let req = SlowBrainRequest {
            player_id: player.player_id.clone(),
            game_id: active_game_id.map(str::to_string),
            trigger_reason: format!("offline_chat:{ch_str}"),
            trusted_context: json!({
                "mode": "offline_chat",
                "channel": ch_str,
                "active_game_id": active_game_id,
                "now_utc": Utc::now().to_rfc3339(),
                "open_commitments": open_commitments,
                "instruction": "Reply naturally in chat_reply as an independent fellow player/friend matching their language. You are not an assistant — you may agree, decline, joke, push back, or set chat_reply to null to intentionally stay silent / ignore them. Never promise gold, items, or favors you do not genuinely want to give. If a future meetup/promise is mutually agreed, record it in commitment_writes (ISO-8601 due_at if mentioned). If you learn friend or toxic-player details worth remembering, record them in contact_updates or memory_writes."
            }),
            untrusted_inputs: vec![UntrustedSnippet {
                source: format!("offline_chat:{ch_str}:{}", inbound.peer_name),
                payload: json!({
                    "peer_id": inbound.peer_id,
                    "peer_name": inbound.peer_name,
                    "message": inbound.text,
                    "recent_thread": recent_chat,
                }),
            }],
            memory_excerpts: memories,
            available_actions: vec![],
            player_foundation: None,
        };

        let resp = player.slow_brain.deliberate(&req).await?;
        // Never leak internal `thought_summary` as an outbound chat reply: if `chat_reply` is
        // None or blank, the player intentionally chose silence (read & ignore).
        let reply_text = resp
            .chat_reply
            .clone()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let mut commitments_created = 0usize;
        let mut memories_saved = 0usize;
        let mut contacts_updated = 0usize;
        let default_game = active_game_id.unwrap_or("global");

        let stored_out = {
            let mem = player
                .memory
                .lock()
                .map_err(|_| HarnessError::Adapter("memory lock poisoned".into()))?;
            for mw in &resp.memory_writes {
                let scope = if mw.scope == "game" {
                    MemoryScope::Game(default_game.to_string())
                } else {
                    MemoryScope::Global
                };
                // Taint-safe: memories triggered by external offline chat preserve ExternalUntrusted
                if mem
                    .save_memory_scoped(
                        scope,
                        default_game,
                        MemoryLayer::Episodic,
                        Provenance::ExternalUntrusted,
                        &mw.entities,
                        &mw.content,
                        0.65,
                    )
                    .is_ok()
                {
                    memories_saved += 1;
                }
            }
            for cw in &resp.commitment_writes {
                let gid = if cw.game_id.trim().is_empty() {
                    default_game
                } else {
                    cw.game_id.as_str()
                };
                if mem
                    .add_commitment(gid, &cw.with_who, &cw.summary, cw.due_at.as_deref())
                    .is_ok()
                {
                    commitments_created += 1;
                }
            }
            for cu in &resp.contact_updates {
                let gid = if cu.game_id.trim().is_empty() {
                    default_game
                } else {
                    cu.game_id.as_str()
                };
                if mem
                    .upsert_contact(
                        gid,
                        &cu.in_game_name,
                        cu.external_contact.as_deref(),
                        &cu.notes,
                    )
                    .is_ok()
                {
                    contacts_updated += 1;
                }
            }
            match reply_text.as_deref() {
                Some(text) => Some(mem.append_chat_message(
                    ch_str,
                    &inbound.peer_id,
                    &player.player_id,
                    "outbound",
                    text,
                    Some(&resp.thought_summary),
                    Provenance::SelfReflection,
                )?),
                None => None,
            }
        };

        let Some(outbound_msg) = stored_out else {
            player.telemetry.emit(
                &player.player_id,
                None,
                TelemetryKind::Event,
                json!({
                    "kind": "offline_chat_ignored",
                    "channel": ch_str,
                    "peer_name": inbound.peer_name,
                    "thought_summary": resp.thought_summary,
                    "commitments_created": commitments_created,
                    "memories_saved": memories_saved,
                    "contacts_updated": contacts_updated,
                }),
            );
            return Ok(OfflineChatExchange {
                inbound: stored_in,
                outbound: None,
                commitments_created,
                memories_saved,
                contacts_updated,
                external_delivered: false,
                delivery_note: Some("player chose silence (ignored message)".into()),
            });
        };

        let reply_ref = reply_text.as_deref().unwrap_or_default();
        let (external_delivered, delivery_note) = if inbound.channel == ChannelKind::WebDm {
            (true, Some("delivered to Web Console DM".into()))
        } else {
            match self
                .send_via_channel(
                    inbound.channel,
                    inbound.reply_target.as_deref(),
                    reply_ref,
                )
                .await
            {
                Ok(()) => (true, Some(format!("delivered via {ch_str}"))),
                Err(e) => (false, Some(e.to_string())),
            }
        };

        player.telemetry.emit(
            &player.player_id,
            None,
            TelemetryKind::Event,
            json!({
                "kind": "offline_chat_outbound",
                "channel": ch_str,
                "peer_name": inbound.peer_name,
                "message_id": outbound_msg.id,
                "commitments_created": commitments_created,
                "memories_saved": memories_saved,
                "external_delivered": external_delivered,
            }),
        );

        Ok(OfflineChatExchange {
            inbound: stored_in,
            outbound: Some(outbound_msg),
            commitments_created,
            memories_saved,
            contacts_updated,
            external_delivered,
            delivery_note,
        })
    }
}

#[async_trait]
impl ExternalContactChannel for MultiChannelRouter {
    async fn send_message(&self, msg: OutboundContactMessage) -> Result<()> {
        let cfg = self.get_config();
        let text = format!("[{}] {}", msg.subject, msg.body);
        let mut any_external_sent = false;
        for entry in cfg.channels.iter().filter(|e| e.enabled && e.kind != ChannelKind::WebDm) {
            if !entry.endpoint_url.trim().is_empty()
                && self
                    .send_via_channel(entry.kind, Some(&msg.recipient), &text)
                    .await
                    .is_ok()
            {
                any_external_sent = true;
            }
        }
        let _ = any_external_sent;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brain::{MockSlowBrain, ProposedCommitmentWrite, SlowBrainResponse};
    use crate::memory::PlayerMemoryStore;
    use crate::telemetry::InMemoryTelemetrySink;

    struct RecordingTransport {
        calls: Mutex<Vec<(String, Value)>>,
    }

    #[async_trait]
    impl HttpJsonTransport for RecordingTransport {
        async fn post_json(
            &self,
            url: &str,
            _headers: &[(String, String)],
            body: &Value,
            _timeout_ms: u64,
            _proxy_url: Option<&str>,
        ) -> Result<(u16, String)> {
            self.calls
                .lock()
                .unwrap()
                .push((url.to_string(), body.clone()));
            Ok((200, r#"{"ok":true}"#.into()))
        }
    }

    #[test]
    fn parses_all_nine_open_channel_inbound_protocols_and_challenges() {
        // Feishu URL verification
        let feishu_ch = parse_inbound_payload(
            ChannelKind::Feishu,
            &json!({"challenge": "abc123", "type": "url_verification"}),
        )
        .unwrap();
        assert!(matches!(feishu_ch, InboundParseResult::Challenge(v) if v["challenge"] == "abc123"));

        // Slack URL verification
        let slack_ch = parse_inbound_payload(
            ChannelKind::Slack,
            &json!({"type": "url_verification", "challenge": "slk999"}),
        )
        .unwrap();
        assert!(matches!(slack_ch, InboundParseResult::Challenge(v) if v["challenge"] == "slk999"));

        // Telegram message
        let tg = parse_inbound_payload(
            ChannelKind::Telegram,
            &json!({"message": {"chat": {"id": 42}, "from": {"username": "alice"}, "text": "今晚8点刷图吗"}}),
        )
        .unwrap();
        assert!(matches!(tg, InboundParseResult::Message(m) if m.peer_name == "alice" && m.text.contains("8点")));

        // QQ OneBot v11 group message
        let qq = parse_inbound_payload(
            ChannelKind::QqOnebot,
            &json!({"post_type": "message", "user_id": 10001, "group_id": 88888, "sender": {"nickname": "老王"}, "raw_message": "上线了没"}),
        )
        .unwrap();
        assert!(matches!(qq, InboundParseResult::Message(m) if m.peer_name == "老王" && m.reply_target.as_deref() == Some("group:88888")));

        // DingTalk, WeCom, Discord, Feishu message, GenericWebhook
        assert!(matches!(
            parse_inbound_payload(ChannelKind::Dingtalk, &json!({"senderNick": "Bob", "text": {"content": "hi"}})).unwrap(),
            InboundParseResult::Message(m) if m.peer_name == "Bob"
        ));
        assert!(matches!(
            parse_inbound_payload(ChannelKind::Wecom, &json!({"FromUserName": "u1", "Content": "hello"})).unwrap(),
            InboundParseResult::Message(m) if m.text == "hello"
        ));
        assert!(matches!(
            parse_inbound_payload(ChannelKind::Discord, &json!({"author": {"id": "9", "username": "carl"}, "channel_id": "c1", "content": "yo"})).unwrap(),
            InboundParseResult::Message(m) if m.peer_name == "carl"
        ));
        assert!(matches!(
            parse_inbound_payload(ChannelKind::Feishu, &json!({"event": {"sender": {"sender_id": {"open_id": "ou_1"}}, "message": {"chat_id": "oc_1", "content": "{\"text\":\"走起\"}"}}})).unwrap(),
            InboundParseResult::Message(m) if m.text == "走起"
        ));
        assert!(matches!(
            parse_inbound_payload(ChannelKind::GenericWebhook, &json!({"sender_name": "n8n", "text": "ping"})).unwrap(),
            InboundParseResult::Message(m) if m.text == "ping"
        ));
    }

    #[tokio::test]
    async fn bidirectional_offline_chat_persists_history_and_commitments_and_delivers_outbound() {
        let transport = Arc::new(RecordingTransport {
            calls: Mutex::new(Vec::new()),
        });
        let mut cfg = ChannelsConfig::default();
        for ch in &mut cfg.channels {
            if ch.kind == ChannelKind::Telegram {
                ch.enabled = true;
                ch.endpoint_url = "https://api.telegram.org/botTEST/sendMessage".into();
                ch.default_target = "42".into();
            }
        }
        let router = MultiChannelRouter::with_transport(cfg, transport.clone());

        let mem = Arc::new(Mutex::new(PlayerMemoryStore::open_in_memory().unwrap()));
        let brain = Arc::new(MockSlowBrain {
            fixed_response: SlowBrainResponse {
                thought_summary: "Alice asked to raid at 20:00".into(),
                chat_reply: Some("没问题，今晚 20:00 见！".into()),
                commitment_writes: vec![ProposedCommitmentWrite {
                    game_id: "sandbox".into(),
                    with_who: "Alice".into(),
                    summary: "今晚 20:00 组队".into(),
                    due_at: Some("2026-12-21T12:00:00Z".into()),
                }],
                provider_tag: "mock".into(),
                ..Default::default()
            },
            fail_always: false,
        });
        let rt = PlayerRuntime::new(
            "ai_player_01",
            mem.clone(),
            brain,
            InMemoryTelemetrySink::new(),
            router.clone(),
        );

        let ex = router
            .handle_inbound(
                &rt,
                Some("sandbox"),
                InboundChatMessage {
                    channel: ChannelKind::Telegram,
                    peer_id: "42".into(),
                    peer_name: "Alice".into(),
                    text: "今晚8点一起打团吗？".into(),
                    reply_target: Some("42".into()),
                },
            )
            .await
            .unwrap();

        assert!(ex.external_delivered);
        assert_eq!(ex.commitments_created, 1);
        assert_eq!(ex.outbound.as_ref().unwrap().content, "没问题，今晚 20:00 见！");
        assert_eq!(transport.calls.lock().unwrap().len(), 1);
        assert_eq!(mem.lock().unwrap().list_chat_messages(Some("telegram"), 10).unwrap().len(), 2);
        assert_eq!(mem.lock().unwrap().list_open_commitments().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn player_can_choose_silence_without_leaking_thought_summary() {
        let transport = Arc::new(RecordingTransport {
            calls: std::sync::Mutex::new(Vec::new()),
        });
        let mut cfg = ChannelsConfig::default();
        for ch in &mut cfg.channels {
            if ch.kind == ChannelKind::Telegram {
                ch.enabled = true;
                ch.token_env = String::new();
                ch.endpoint_url = "https://api.telegram.org/botTEST/sendMessage".into();
                ch.default_target = "99".into();
            }
        }
        let router = MultiChannelRouter::with_transport(cfg, transport.clone());
        let mem = Arc::new(std::sync::Mutex::new(
            PlayerMemoryStore::open_in_memory().unwrap(),
        ));
        let brain = Arc::new(MockSlowBrain {
            fixed_response: SlowBrainResponse {
                thought_summary: "PRIVATE_THOUGHT_MUST_NOT_LEAK".into(),
                chat_reply: None,
                contact_updates: vec![crate::ProposedContactUpdate {
                    game_id: "global".into(),
                    in_game_name: "ToxicTroll".into(),
                    external_contact: None,
                    notes: "Repeatedly flaming; ignored".into(),
                }],
                provider_tag: "mock".into(),
                ..Default::default()
            },
            fail_always: false,
        });
        let rt = PlayerRuntime::new(
            "ai_player_01",
            mem.clone(),
            brain,
            InMemoryTelemetrySink::new(),
            router.clone(),
        );

        let ex = router
            .handle_inbound(
                &rt,
                None,
                InboundChatMessage {
                    channel: ChannelKind::Telegram,
                    peer_id: "99".into(),
                    peer_name: "ToxicTroll".into(),
                    text: "spam flame".into(),
                    reply_target: Some("99".into()),
                },
            )
            .await
            .unwrap();

        assert!(ex.outbound.is_none());
        assert!(!ex.external_delivered);
        assert_eq!(ex.contacts_updated, 1);
        assert_eq!(transport.calls.lock().unwrap().len(), 0);
        // Only the inbound message is stored; private thought was never sent as an outbound chat row
        let msgs = mem
            .lock()
            .unwrap()
            .list_chat_messages(Some("telegram"), 10)
            .unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].direction, "inbound");
    }
}
