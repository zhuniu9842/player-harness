use async_trait::async_trait;
use tokio::sync::broadcast;

use crate::error::Result;
use crate::model::{ActionResult, GameEvent, PlayerAction, PlayerCredentials, WorldSnapshot};

/// One isolated live session bound to a single player account.
#[async_trait]
pub trait PlayerSession: Send + Sync {
    fn session_id(&self) -> &str;
    fn game_id(&self) -> &str;
    fn account_name(&self) -> &str;

    /// Returns only what this player can legitimately observe right now.
    async fn observe(&self) -> Result<WorldSnapshot>;

    /// Executes a single semantic action through the game's normal player rules.
    async fn execute(&self, action: PlayerAction) -> Result<ActionResult>;

    /// Subscribes to the real-time event stream for this player.
    fn subscribe_events(&self) -> broadcast::Receiver<GameEvent>;

    async fn disconnect(&self) -> Result<()>;
}

/// Pluggable game driver ("Windows/PS5 driver" for a specific game).
#[async_trait]
pub trait GameAdapter: Send + Sync {
    fn game_id(&self) -> &str;
    async fn connect(&self, creds: PlayerCredentials) -> Result<Box<dyn PlayerSession>>;
}
