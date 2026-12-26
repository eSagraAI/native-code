//! Bot-to-Bot delegation metadata. Delegations are persisted both in the
//! roster (a per-Bot ledger of threads for status, routing and anti-loop
//! bounds) and in the chat transcripts as compact cards.
use serde::{Deserialize, Serialize};

/// Maximum Bot-to-Bot legs in one delegation chain. An explicit continuation
/// of a thread must stay below this bound; the automatic reply takes the last
/// leg, so automatic relays are always finite.
pub const MAX_DELEGATION_HOPS: u32 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DelegationStatus {
    #[default]
    Sent,
    Working,
    Replied,
    Failed,
}

impl DelegationStatus {
    pub fn id(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Working => "working",
            Self::Replied => "replied",
            Self::Failed => "failed",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "sent" => Some(Self::Sent),
            "working" => Some(Self::Working),
            "replied" => Some(Self::Replied),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
    pub fn terminal(self) -> bool {
        matches!(self, Self::Replied | Self::Failed)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DelegationSide {
    /// The Bot that started the delegation (the card lives in its chat).
    #[default]
    Outgoing,
    /// The Bot that received it (the incoming card lives in its chat).
    Incoming,
}

/// A Bot's identity as carried by a delegation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DelegationPeer {
    pub id: String,
    pub name: String,
    pub mascot: String,
    pub color: u32,
}

impl DelegationPeer {
    pub fn of(bot: &super::Bot) -> Self {
        Self {
            id: bot.id.clone(),
            name: bot.label(),
            mascot: bot.mascot.clone(),
            color: bot.color,
        }
    }
}

/// One Bot's record of a delegation thread. The sender holds an `Outgoing`
/// record for each message it starts, and the recipient an `Incoming` one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Delegation {
    pub thread_id: String,
    pub side: DelegationSide,
    pub from: DelegationPeer,
    pub to: DelegationPeer,
    pub text: String,
    pub reply: Option<String>,
    pub status: DelegationStatus,
    /// Legs walked in this chain (1 for a fresh send).
    pub hop: u32,
    /// The queued message was an automatic reply back to the initiator.
    pub is_reply: bool,
    /// Outbox message that carried this delegation to its recipient.
    pub message_id: String,
    /// Wake-up message the reply created in the sender's outbox.
    pub reply_message_id: Option<String>,
    pub sent_at: u64,
    pub started_at: Option<u64>,
    pub replied_at: Option<u64>,
    pub error: Option<String>,
    /// The thread of the owning Bot this record's card lives in; `None` is
    /// the main one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_thread: Option<String>,
    /// How the original message was requested to enter the recipient.
    #[serde(default)]
    pub mode: crate::delivery::SendMode,
    /// Delivery state of the current leg (queued/steered/delivered/failed).
    #[serde(default)]
    pub delivery: crate::delivery::DeliveryStatus,
    /// Request id that created this leg, so retries are idempotent even when
    /// continuing a delegation chain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

impl Delegation {
    /// The other Bot in this record (the one a card opens).
    pub fn other(&self) -> &DelegationPeer {
        match self.side {
            DelegationSide::Outgoing => &self.to,
            DelegationSide::Incoming => &self.from,
        }
    }
    /// Stable transcript card id for this side of the thread and its hop.
    pub fn card_id(&self) -> String {
        match self.side {
            DelegationSide::Outgoing => format!("{}:{}:out", self.thread_id, self.hop),
            DelegationSide::Incoming => format!("{}:{}:in", self.thread_id, self.hop),
        }
    }
    /// Stable transcript card id for the reply delivery card (sender side).
    pub fn reply_card_id(&self) -> String {
        format!("{}:{}:reply", self.thread_id, self.hop)
    }
    /// The owning Bot's thread this record belongs to.
    pub fn bot_thread_id(&self) -> &str {
        self.bot_thread.as_deref().unwrap_or(super::MAIN_THREAD)
    }
    /// Whether another reply/continuation is still expected.
    pub fn active(&self) -> bool {
        !self.status.terminal()
    }
}

/// Metadata carried by a queued `Message` that came from another Bot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MessageDelegation {
    pub thread_id: String,
    pub from: DelegationPeer,
    pub to: DelegationPeer,
    pub hop: u32,
    /// True for the automatic reply back to the Bot that started the thread.
    pub is_reply: bool,
}

impl MessageDelegation {
    pub fn label(&self) -> String {
        if self.is_reply {
            format!("Reply from {}", self.from.name)
        } else {
            format!("Message from {}", self.from.name)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delegation_round_trips_and_extracts_peers_and_cards() {
        let record = Delegation {
            thread_id: "thread-1".into(),
            side: DelegationSide::Outgoing,
            from: DelegationPeer {
                id: "a".into(),
                name: "Leader - NativeCode".into(),
                mascot: "ghost".into(),
                color: 0x4f8ef7,
            },
            to: DelegationPeer {
                id: "b".into(),
                name: "Correo".into(),
                mascot: "cat".into(),
                color: 0xe25a9e,
            },
            text: "Revisa el PR".into(),
            reply: Some("Listo".into()),
            status: DelegationStatus::Replied,
            hop: 1,
            sent_at: 10,
            replied_at: Some(20),
            ..Default::default()
        };
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json["threadId"], "thread-1");
        assert_eq!(json["side"], "outgoing");
        assert_eq!(json["status"], "replied");
        assert_eq!(json["from"]["name"], "Leader - NativeCode");
        let loaded: Delegation = serde_json::from_value(json).unwrap();
        assert_eq!(loaded, record);
        assert_eq!(loaded.card_id(), "thread-1:1:out");
        assert_eq!(loaded.reply_card_id(), "thread-1:1:reply");
        assert_eq!(loaded.other().name, "Correo");
        assert!(!loaded.active());
        assert!(DelegationStatus::parse("working").unwrap() == DelegationStatus::Working);
        let legacy: Delegation = serde_json::from_str(r#"{"threadId":"old"}"#).unwrap();
        assert_eq!(legacy.status, DelegationStatus::Sent);
        assert_eq!(legacy.mode, crate::delivery::SendMode::Queue);
        assert_eq!(legacy.delivery, crate::delivery::DeliveryStatus::Queued);
        assert!(legacy.request_id.is_none());
        let modern = Delegation {
            mode: crate::delivery::SendMode::Steer,
            delivery: crate::delivery::DeliveryStatus::Steered,
            request_id: Some("req-1".into()),
            ..record.clone()
        };
        let encoded = serde_json::to_value(&modern).unwrap();
        assert_eq!(encoded["mode"], "steer");
        assert_eq!(encoded["delivery"], "steered");
        assert_eq!(encoded["requestId"], "req-1");
        assert_eq!(
            serde_json::from_value::<Delegation>(encoded).unwrap(),
            modern
        );
        let note = MessageDelegation {
            thread_id: "t".into(),
            from: record.to.clone(),
            to: record.from.clone(),
            hop: 2,
            is_reply: true,
        };
        assert_eq!(note.label(), "Reply from Correo");
    }
}
