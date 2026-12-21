use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::Utc;

use crate::error::{HarnessError, Result};
use crate::model::PlayerAction;

/// Mechanical fairness guardrails ensuring AI players obey human-equivalent cadence & rules.
#[derive(Debug, Clone)]
pub struct ParityPolicy {
    pub min_action_interval: Duration,
    pub min_chat_interval: Duration,
    pub max_chat_chars: usize,
    pub max_move_step_distance: i32,
}

impl Default for ParityPolicy {
    fn default() -> Self {
        Self {
            min_action_interval: Duration::from_millis(250),
            min_chat_interval: Duration::from_millis(1200),
            max_chat_chars: 180,
            max_move_step_distance: 600,
        }
    }
}

struct GateState {
    last_action: Option<Instant>,
    last_chat: Option<Instant>,
}

pub struct ParityGate {
    policy: ParityPolicy,
    state: Mutex<GateState>,
}

impl ParityGate {
    pub fn new(policy: ParityPolicy) -> Self {
        Self {
            policy,
            state: Mutex::new(GateState {
                last_action: None,
                last_chat: None,
            }),
        }
    }

    pub fn check_and_record(&self, action: &PlayerAction) -> Result<()> {
        let now = Instant::now();
        let mut st = self
            .state
            .lock()
            .map_err(|_| HarnessError::ParityRejected("parity gate lock poisoned".into()))?;

        if let Some(prev) = st.last_action
            && now.duration_since(prev) < self.policy.min_action_interval
        {
            return Err(HarnessError::ParityRejected(format!(
                "action rate limit exceeded (min {:?})",
                self.policy.min_action_interval
            )));
        }

        match action {
            PlayerAction::Chat { message, .. } => {
                if message.trim().is_empty() {
                    return Err(HarnessError::ParityRejected("empty chat message".into()));
                }
                if message.chars().count() > self.policy.max_chat_chars {
                    return Err(HarnessError::ParityRejected(format!(
                        "chat exceeds {} chars",
                        self.policy.max_chat_chars
                    )));
                }
                if let Some(prev_chat) = st.last_chat
                    && now.duration_since(prev_chat) < self.policy.min_chat_interval
                {
                    return Err(HarnessError::ParityRejected(format!(
                        "chat cooldown active (min {:?})",
                        self.policy.min_chat_interval
                    )));
                }
                st.last_chat = Some(now);
            }
            PlayerAction::MoveTo { x, y } => {
                if x.abs() > 100_000 || y.abs() > 100_000 {
                    return Err(HarnessError::ParityRejected(
                        "coordinates out of valid map bounds".into(),
                    ));
                }
            }
            _ => {}
        }

        st.last_action = Some(now);
        tracing::info!(
            target: "parity_audit",
            at = %Utc::now().to_rfc3339(),
            ?action,
            "parity_gate_allowed"
        );
        Ok(())
    }

    pub fn max_move_step_distance(&self) -> i32 {
        self.policy.max_move_step_distance
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChatChannel;

    #[test]
    fn enforces_chat_length_and_rate_limit() {
        let gate = ParityGate::new(ParityPolicy {
            min_action_interval: Duration::from_millis(10),
            min_chat_interval: Duration::from_secs(5),
            max_chat_chars: 10,
            max_move_step_distance: 600,
        });

        let too_long = PlayerAction::Chat {
            channel: ChatChannel::Nearby,
            target: None,
            message: "0123456789abcdef".into(),
        };
        assert!(gate.check_and_record(&too_long).is_err());

        let ok_chat = PlayerAction::Chat {
            channel: ChatChannel::Nearby,
            target: None,
            message: "hi".into(),
        };
        assert!(gate.check_and_record(&ok_chat).is_ok());
        // Immediate second chat hits cooldown
        assert!(gate.check_and_record(&ok_chat).is_err());
    }
}
