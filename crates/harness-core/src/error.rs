use thiserror::Error;

#[derive(Debug, Error)]
pub enum HarnessError {
    #[error("parity gate rejected action: {0}")]
    ParityRejected(String),

    #[error("parity or risk policy violation: {0}")]
    ParityViolation(String),

    #[error("adapter error: {0}")]
    Adapter(String),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("session not found: {0}")]
    SessionNotFound(String),

    #[error("storage error: {0}")]
    Storage(#[from] rusqlite::Error),

    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, HarnessError>;
