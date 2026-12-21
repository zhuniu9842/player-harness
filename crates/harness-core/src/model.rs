use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Strictly player-level credentials.
/// Anti-backdoor invariant: no database credentials, GM tokens, or admin flags exist here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerCredentials {
    pub game_id: String,
    pub server_addr: String,
    pub account_name: String,
    pub password: String,
    pub preferred_character: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position2D {
    pub area_id: u32,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfState {
    pub character_name: String,
    pub job_name: String,
    pub level: u16,
    pub hp: u32,
    pub max_hp: u32,
    pub mp: u32,
    pub max_mp: u32,
    pub fatigue: u16,
    pub max_fatigue: u16,
    pub gold: u64,
    pub pos: Position2D,
}

/// Only attributes visually observable to a human player in the same town area.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisiblePlayer {
    pub name: String,
    pub job_name: String,
    pub level: u16,
    pub pos: Position2D,
    pub shop_title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub game_id: String,
    pub area_name: String,
    pub self_state: SelfState,
    pub visible_players: Vec<VisiblePlayer>,
    pub recent_events: Vec<GameEvent>,
    pub captured_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatChannel {
    Nearby,
    Party,
    Guild,
    Megaphone,
    Whisper,
}

/// Real-time events observable by this player's own game connection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GameEvent {
    ChatReceived {
        channel: ChatChannel,
        sender: String,
        message: String,
        at: DateTime<Utc>,
    },
    PlayerEnteredArea {
        player: VisiblePlayer,
        at: DateTime<Utc>,
    },
    PlayerLeftArea {
        player_name: String,
        at: DateTime<Utc>,
    },
    PartyInviteReceived {
        from_player: String,
        at: DateTime<Utc>,
    },
    TradeRequested {
        from_player: String,
        at: DateTime<Utc>,
    },
    MailArrived {
        unread_count: u16,
        at: DateTime<Utc>,
    },
    SystemNotice {
        message: String,
        at: DateTime<Utc>,
    },
    Disconnected {
        reason: String,
        at: DateTime<Utc>,
    },
}

/// Semantic actions legally executable by any normal player.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlayerAction {
    MoveTo {
        x: i32,
        y: i32,
    },
    Chat {
        channel: ChatChannel,
        target: Option<String>,
        message: String,
    },
    PartyInvite {
        player_name: String,
    },
    PartyRespond {
        from_player: String,
        accept: bool,
    },
    TradeRequest {
        player_name: String,
    },
    TradeRespond {
        from_player: String,
        accept: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionResult {
    pub accepted: bool,
    pub detail: String,
    pub executed_at: DateTime<Utc>,
}
