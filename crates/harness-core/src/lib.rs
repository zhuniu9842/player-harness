pub mod adapter;
pub mod brain;
pub mod channels;
pub mod error;
pub mod memory;
pub mod model;
pub mod parity;
pub mod runtime;
pub mod session;
pub mod telemetry;

pub use adapter::{GameAdapter, PlayerSession};
pub use brain::{
    CandidateKind, CliSubprocessConfig, CliSubprocessSlowBrain, DEFAULT_PLAYER_FOUNDATION,
    DecisionAnswer, DecisionBrainProvider, DecisionCandidate, DecisionQuery,
    DisabledDecisionBrain, ESCALATE_UNKNOWN_CANDIDATE, FallbackSlowBrain, HttpDecisionsConfig,
    HttpDecisionsProvider, HttpJsonTransport, KeepAliveHttpTransport, MockSlowBrain,
    OpenAiCompatConfig, OpenAiCompatSlowBrain, ProposedAction, ProposedCommitmentWrite,
    ProposedContactUpdate, ProposedMemoryWrite, RuleMockDecisionBrain, SessionControlCommand,
    SlowBrainProvider, SlowBrainRequest, SlowBrainResponse, SystemCurlTransport, TokenUsage,
    UntrustedSnippet,
};
pub use channels::{
    ChannelEntryConfig, ChannelKind, ChannelsConfig, InboundChatMessage, InboundParseResult,
    MultiChannelRouter, OfflineChatExchange, parse_inbound_payload,
};
pub use error::{HarnessError, Result};
pub use memory::{
    ChatMessage, Commitment, Contact, MemoryEntry, MemoryLayer, MemoryScope, Playbook,
    PlayerMemoryStore, Provenance,
};
pub use model::{
    ActionResult, ChatChannel, GameEvent, PlayerAction, PlayerCredentials, Position2D, SelfState,
    VisiblePlayer, WorldSnapshot,
};
pub use ogap_protocol as ogap;
pub use parity::{ParityGate, ParityPolicy};
pub use runtime::{
    ExternalContactChannel, InMemoryContactChannel, OutboundContactMessage, PlayerRuntime,
    WebhookChannelConfig, WebhookContactChannel, redact_secrets,
};
pub use session::{
    CartridgeCatalog, CartridgeEntry, ControlLeaseState, DecisionHandlingOutcome,
    RiskGovernorConfig, SessionRuntime,
};
pub use telemetry::{
    InMemoryTelemetrySink, JsonlTelemetrySink, TelemetryKind, TelemetryRecord, TelemetrySink,
};
