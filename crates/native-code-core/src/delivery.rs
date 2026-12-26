//! Shared steering/queue semantics for messages sent into a running or queued
//! conversation. A caller picks a [`SendMode`] (steer when possible, always
//! queue, or auto) and observes a [`DeliveryStatus`] on the accepted message.
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How a message should enter the target conversation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SendMode {
    /// Steer an active turn when the harness and conversation allow it;
    /// otherwise queue for the next turn. Never fails just because steering
    /// is unavailable.
    Auto,
    /// Prefer steering; if unavailable, queue and report why. Same fallback
    /// rule as [`SendMode::Auto`], kept as an explicit intent.
    Steer,
    /// Always wait in FIFO order for the turn boundary. Default for stored
    /// messages and approvals so legacy data never starts steering on its own.
    #[default]
    Queue,
}

impl SendMode {
    pub fn id(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Steer => "steer",
            Self::Queue => "queue",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "steer" => Some(Self::Steer),
            "queue" => Some(Self::Queue),
            _ => None,
        }
    }
    /// Whether this mode may try steering into an active turn.
    pub fn may_steer(self) -> bool {
        !matches!(self, Self::Queue)
    }
}

/// Lifecycle of one accepted message. The UI and API report these exact slugs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DeliveryStatus {
    /// Persisted in the target queue, waiting for its turn.
    #[default]
    Queued,
    /// Handed to the provider's active turn as a mid-turn steer.
    Steered,
    /// Accepted into a turn (new turn or acknowledged steer) and committed to
    /// the transcript.
    Delivered,
    /// Rejected or interrupted before acceptance; the error is retained and
    /// the message can be retried.
    Failed,
}

impl DeliveryStatus {
    pub fn id(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Steered => "steered",
            Self::Delivered => "delivered",
            Self::Failed => "failed",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "queued" => Some(Self::Queued),
            "steered" => Some(Self::Steered),
            "delivered" => Some(Self::Delivered),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
    pub fn terminal(self) -> bool {
        matches!(self, Self::Delivered | Self::Failed)
    }
}

/// Parses the optional `mode` field shared by app actions and tools. Omitted
/// or `null` means [`SendMode::Auto`] for send requests (never stored data).
pub fn mode_from_input(input: &Value) -> Result<SendMode, String> {
    match input.get("mode") {
        None | Some(Value::Null) => Ok(SendMode::Auto),
        Some(Value::String(mode)) => {
            SendMode::parse(mode).ok_or_else(|| "mode must be auto, steer or queue".into())
        }
        Some(_) => Err("mode must be auto, steer or queue".into()),
    }
}

/// Parses an optional stored `mode` field; omitted/invalid stored values fall
/// back to [`SendMode::Queue`] for backward compatibility.
pub fn stored_mode(input: &Value) -> SendMode {
    input
        .get("mode")
        .and_then(Value::as_str)
        .and_then(SendMode::parse)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mode_and_status_round_trip_stable_slugs() {
        for mode in [SendMode::Auto, SendMode::Steer, SendMode::Queue] {
            let text = serde_json::to_string(&mode).unwrap();
            assert_eq!(text, format!("\"{}\"", mode.id()));
            assert_eq!(SendMode::parse(mode.id()), Some(mode));
            assert_eq!(serde_json::from_str::<SendMode>(&text).unwrap(), mode);
        }
        for status in [
            DeliveryStatus::Queued,
            DeliveryStatus::Steered,
            DeliveryStatus::Delivered,
            DeliveryStatus::Failed,
        ] {
            let text = serde_json::to_string(&status).unwrap();
            assert_eq!(text, format!("\"{}\"", status.id()));
            assert_eq!(DeliveryStatus::parse(status.id()), Some(status));
            assert_eq!(
                serde_json::from_str::<DeliveryStatus>(&text).unwrap(),
                status
            );
        }
    }

    #[test]
    fn mode_input_defaults_to_auto_and_rejects_unknown_values() {
        assert_eq!(mode_from_input(&json!({})).unwrap(), SendMode::Auto);
        assert_eq!(
            mode_from_input(&json!({"mode": "steer"})).unwrap(),
            SendMode::Steer
        );
        assert_eq!(
            mode_from_input(&json!({"mode": "queue"})).unwrap(),
            SendMode::Queue
        );
        assert_eq!(
            mode_from_input(&json!({"mode": "auto"})).unwrap(),
            SendMode::Auto
        );
        assert!(mode_from_input(&json!({"mode": "later"})).is_err());
        assert!(mode_from_input(&json!({"mode": 3})).is_err());
    }

    #[test]
    fn stored_messages_without_mode_default_to_queue() {
        assert_eq!(stored_mode(&json!({})), SendMode::Queue);
        assert_eq!(stored_mode(&json!({"mode": "steer"})), SendMode::Steer);
        assert_eq!(stored_mode(&json!({"mode": "bogus"})), SendMode::Queue);
        assert!(SendMode::Queue.may_steer() == false);
        assert!(SendMode::Auto.may_steer());
        assert!(SendMode::Steer.may_steer());
        assert!(DeliveryStatus::Delivered.terminal());
        assert!(DeliveryStatus::Failed.terminal());
        assert!(!DeliveryStatus::Queued.terminal());
        assert!(!DeliveryStatus::Steered.terminal());
    }
}
