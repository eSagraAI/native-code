//! Per-message chat annotations: reactions and pinned messages.
//!
//! Reactions and pins belong to the session, not to the provider, and are keyed
//! by the first transcript row of each message. Keeping them beside the
//! transcript (rather than inside the provider payload) means a branch or an
//! export can carry them without duplicating tool effects or provider state.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The short reaction palette offered under messages and in the message menu.
pub const REACTION_PALETTE: [&str; 6] = ["👍", "❤️", "😄", "🎉", "👀", "✅"];

/// The local author used for reactions toggled from the desktop UI.
pub const LOCAL_AUTHOR: &str = "user";

/// Human-readable names for the palette, primarily for accessible labels.
pub fn reaction_name(emoji: &str) -> &'static str {
    match emoji {
        "👍" => "Thumbs up",
        "❤️" => "Heart",
        "😄" => "Smile",
        "🎉" => "Party",
        "👀" => "Eyes",
        "✅" => "Check",
        _ => "Reaction",
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub emoji: String,
    /// Who reacted. `user` is the local desktop author; bot/provider authors can
    /// be stored in the same list without losing track of their origin.
    pub author: String,
}
impl Reaction {
    pub fn new(emoji: impl Into<String>, author: impl Into<String>) -> Self {
        Self {
            emoji: emoji.into(),
            author: author.into(),
        }
    }
}

/// Persisted annotations for one conversation. Keys are the first row index of
/// each message in the session transcript.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatMeta {
    pub reactions: BTreeMap<usize, Vec<Reaction>>,
    pub pinned: BTreeSet<usize>,
}

impl ChatMeta {
    pub fn is_empty(&self) -> bool {
        self.reactions.is_empty() && self.pinned.is_empty()
    }

    pub fn reactions_for(&self, message: usize) -> &[Reaction] {
        self.reactions.get(&message).map_or(&[], Vec::as_slice)
    }

    pub fn reaction_count(&self, message: usize, emoji: &str) -> usize {
        self.reactions_for(message)
            .iter()
            .filter(|reaction| reaction.emoji == emoji)
            .count()
    }

    pub fn has_reaction(&self, message: usize, emoji: &str, author: &str) -> bool {
        self.reactions_for(message)
            .iter()
            .any(|reaction| reaction.emoji == emoji && reaction.author == author)
    }

    /// Adds or removes one author's reaction. Returns `true` when it is now
    /// present. Empty messages are removed from the map to keep stored JSON tidy.
    pub fn toggle_reaction(&mut self, message: usize, emoji: &str, author: &str) -> bool {
        let emoji = emoji.trim();
        let author = author.trim();
        if emoji.is_empty() || author.is_empty() {
            return false;
        }
        let list = self.reactions.entry(message).or_default();
        if let Some(index) = list
            .iter()
            .position(|reaction| reaction.emoji == emoji && reaction.author == author)
        {
            list.remove(index);
            if list.is_empty() {
                self.reactions.remove(&message);
            }
            false
        } else {
            list.push(Reaction::new(emoji, author));
            true
        }
    }

    /// Toggles a message pin. Returns `true` when the message is now pinned.
    pub fn toggle_pin(&mut self, message: usize) -> bool {
        if self.pinned.remove(&message) {
            false
        } else {
            self.pinned.insert(message);
            true
        }
    }

    pub fn is_pinned(&self, message: usize) -> bool {
        self.pinned.contains(&message)
    }

    /// Copy only annotations whose message lies in `0..through`, shifting them
    /// by `offset`. A branch inserts its origin row at the front, so its
    /// annotations move by one while keeping the same messages marked.
    pub fn prefix(&self, through: usize, offset: usize) -> Self {
        Self {
            reactions: self
                .reactions
                .iter()
                .filter(|(message, _)| **message < through)
                .map(|(message, reactions)| (message + offset, reactions.clone()))
                .collect(),
            pinned: self
                .pinned
                .iter()
                .filter(|message| **message < through)
                .map(|message| message + offset)
                .collect(),
        }
    }
}

/// Where a branched conversation came from. Stored beside the session and
/// included in exports; the transcript also starts with a visible notice row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchOrigin {
    pub source_session: i64,
    pub source_title: String,
    /// First row of the message where the branch was requested.
    pub message_row: usize,
    /// Number of source rows copied into the branch (exclusive prefix end).
    pub through_row: usize,
    pub created_at: u64,
}

/// One branch title prefix, never stacked on repeated branches.
pub fn branch_title(title: &str) -> String {
    let mut base = title.trim();
    while let Some(rest) = base.strip_prefix("(branch) ") {
        base = rest.trim_start();
    }
    if base.is_empty() {
        "(branch) Conversation".into()
    } else {
        format!("(branch) {base}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactions_track_author_counts_and_toggle_cleanly() {
        let mut meta = ChatMeta::default();
        assert!(meta.is_empty());
        assert!(meta.toggle_reaction(4, "👍", "user"));
        assert!(meta.toggle_reaction(4, "👍", "helper"));
        assert!(meta.toggle_reaction(4, "❤️", "user"));
        assert_eq!(meta.reaction_count(4, "👍"), 2);
        assert!(meta.has_reaction(4, "👍", "user"));
        assert_eq!(meta.reaction_count(4, "❤️"), 1);
        assert_eq!(meta.reactions_for(4).len(), 3);

        // Removing the local author's 👍 leaves the other author's reaction intact.
        assert!(!meta.toggle_reaction(4, "👍", "user"));
        assert_eq!(meta.reaction_count(4, "👍"), 1);
        assert!(!meta.has_reaction(4, "👍", "user"));
        assert!(meta.has_reaction(4, "👍", "helper"));
        assert!(!meta.toggle_reaction(4, "❤️", "user"));
        assert_eq!(meta.reactions_for(4).len(), 1);
        assert!(!meta.toggle_reaction(4, "👍", "helper"));
        assert!(meta.reactions.is_empty());
        assert!(meta.is_empty());
    }

    #[test]
    fn pins_toggle_and_prefix_keeps_only_included_messages() {
        let mut meta = ChatMeta::default();
        assert!(meta.toggle_pin(1));
        assert!(meta.toggle_pin(7));
        assert!(meta.is_pinned(1));
        assert!(!meta.toggle_pin(1));
        assert!(!meta.is_pinned(1));
        assert!(meta.toggle_reaction(1, "🎉", "user"));
        assert!(meta.toggle_reaction(7, "👀", "user"));
        assert!(meta.toggle_pin(3));
        let copied = meta.prefix(7, 1);
        assert!(copied.is_pinned(4));
        assert!(!copied.is_pinned(7));
        assert!(
            !copied.is_pinned(8),
            "messages at or after the cutoff are excluded"
        );
        assert_eq!(copied.reaction_count(2, "🎉"), 1);
        assert_eq!(copied.reaction_count(8, "👀"), 0);
        assert!(!copied.reactions.contains_key(&8));
    }

    #[test]
    fn branch_titles_have_exactly_one_prefix() {
        assert_eq!(branch_title("Release plan"), "(branch) Release plan");
        assert_eq!(
            branch_title("(branch) Release plan"),
            "(branch) Release plan"
        );
        assert_eq!(
            branch_title("(branch) (branch) Release plan"),
            "(branch) Release plan"
        );
        assert_eq!(branch_title("  "), "(branch) Conversation");
    }

    #[test]
    fn missing_annotation_defaults_round_trip_through_json() {
        let meta: ChatMeta = serde_json::from_str(r#"{"pinned":[2]}"#).unwrap();
        assert!(meta.reactions.is_empty());
        assert!(meta.is_pinned(2));
        let roundtrip: ChatMeta =
            serde_json::from_str(&serde_json::to_string(&meta).unwrap()).unwrap();
        assert_eq!(roundtrip, meta);
    }
}
