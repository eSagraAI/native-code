//! Shared, side-effect-free notification delivery policy. The host owns OS
//! permission requests, dispatch, settings persistence, and opening sessions.

use std::collections::HashSet;

use serde_json::Value;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Permission {
    Prompt,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Granted,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Denied,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProjectRule {
    pub enabled: bool,
    /// Last suppressed millisecond. A scheduled mute expires at its deadline.
    pub after: u64,
}

impl Default for ProjectRule {
    fn default() -> Self {
        Self {
            enabled: true,
            after: 0,
        }
    }
}

impl ProjectRule {
    /// Read the exact React preference schema, including indefinite null mutes.
    /// Invalid fields are ignored, as in loadNotificationPreferences.
    pub fn from_preferences(preferences: &Value, project: &str, category: &str) -> Self {
        let preference = &preferences[project];
        let disabled = preference["disabled"]
            .as_array()
            .is_some_and(|values| values.iter().any(|value| value.as_str() == Some(category)));
        Self {
            enabled: preference.get("mutedUntil") != Some(&Value::Null) && !disabled,
            after: timestamp(&preference["resumedAt"])
                .max(timestamp(&preference["mutedUntil"]).saturating_sub(1))
                .max(timestamp(&preference["enabledAfter"][category])),
        }
    }

    pub fn allows(self, occurred_at: u64, now: u64) -> bool {
        self.enabled && now > self.after && occurred_at > self.after
    }
}

fn timestamp(value: &Value) -> u64 {
    value
        .as_f64()
        .filter(|number| number.is_finite() && *number >= 0.0)
        .map(|number| number.min(u64::MAX as f64) as u64)
        .unwrap_or(0)
}

pub fn should_notify(
    enabled: bool,
    permission: Permission,
    window_focused: bool,
    session_visible: bool,
) -> bool {
    enabled
        && !(window_focused && session_visible)
        && matches!(permission, Permission::Prompt | Permission::Granted)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Session(i64),
    /// Preserve the due timestamp when clearing: stale clicks must never clear a
    /// newer reminder. The host must clear with Some(due_at) before opening.
    Reminder {
        session_id: i64,
        due_at: u64,
    },
}

impl Target {
    /// Sequence prevents replacement of an earlier banner for this session.
    pub fn tag(self, sequence: u64) -> String {
        match self {
            Self::Session(id) => format!("native-code-session:{id}:{sequence}"),
            Self::Reminder { session_id, due_at } => {
                format!("native-code-reminder:{session_id}:{due_at}")
            }
        }
    }

    /// Stable identity for deduplication, independent of the delivery sequence.
    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    pub fn key(self) -> String {
        match self {
            Self::Session(id) => format!("session:{id}"),
            Self::Reminder { session_id, due_at } => format!("reminder:{session_id}:{due_at}"),
        }
    }

    #[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
    pub fn from_tag(tag: &str) -> Option<Self> {
        if let Some(rest) = tag.strip_prefix("native-code-session:") {
            let (id, sequence) = rest.split_once(':')?;
            sequence.parse::<u64>().ok()?;
            return Some(Self::Session(id.parse().ok()?));
        }
        let (id, due) = tag.strip_prefix("native-code-reminder:")?.split_once(':')?;
        Some(Self::Reminder {
            session_id: id.parse().ok()?,
            due_at: due.parse().ok()?,
        })
    }
}

/// First nonempty paragraph with collapsed whitespace, capped at 240 UTF-16
/// code units like the web UI. Never split a Unicode scalar while truncating.
pub fn clip_body(text: &str) -> String {
    let mut paragraph = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !paragraph.is_empty() {
                break;
            }
        } else {
            paragraph.extend(line.split_whitespace());
        }
    }
    let body = paragraph.join(" ");
    if body.encode_utf16().count() <= 240 {
        return body;
    }
    let mut used = 0;
    let mut clipped = String::new();
    for character in body.chars() {
        used += character.len_utf16();
        if used > 239 {
            break;
        }
        clipped.push(character);
    }
    clipped.push('…');
    clipped
}

/// Count sessions that need input, never individual requests. The badge is
/// independent of notification opt-in, project muting, and visible sessions.
pub fn dock_badge_count(sessions: impl IntoIterator<Item = (i64, bool)>) -> usize {
    sessions
        .into_iter()
        .filter_map(|(id, needs_input)| needs_input.then_some(id))
        .collect::<HashSet<_>>()
        .len()
}

/// Deduplicates and rate-limits OS notification dispatch. The clock is passed
/// in so the policy is deterministic and testable without a real platform.
#[derive(Debug, Default)]
pub struct NotificationGate {
    entries: Vec<(String, u64)>,
}

impl NotificationGate {
    /// An identical target + body is suppressed for this long.
    pub const DEDUPE_MS: u64 = 15_000;
    /// Minimum spacing between distinct notifications.
    pub const MIN_INTERVAL_MS: u64 = 1_500;
    /// Burst window and cap per window.
    pub const WINDOW_MS: u64 = 60_000;
    pub const MAX_PER_WINDOW: usize = 5;

    /// Returns true when the notification may be shown right now.
    pub fn allow(&mut self, key: &str, now: u64) -> bool {
        self.entries
            .retain(|(_, at)| *at <= now && now.saturating_sub(*at) < Self::WINDOW_MS);
        if self
            .entries
            .iter()
            .any(|(previous, at)| previous == key && now.saturating_sub(*at) < Self::DEDUPE_MS)
        {
            return false;
        }
        if self
            .entries
            .last()
            .is_some_and(|(_, at)| now.saturating_sub(*at) < Self::MIN_INTERVAL_MS)
        {
            return false;
        }
        if self.entries.len() >= Self::MAX_PER_WINDOW {
            return false;
        }
        self.entries.push((key.to_owned(), now));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_round_trip_tags_and_keys() {
        let session = Target::Session(42);
        assert_eq!(Target::from_tag(&session.tag(7)), Some(session));
        let reminder = Target::Reminder {
            session_id: 4,
            due_at: 99,
        };
        assert_eq!(Target::from_tag(&reminder.tag(0)), Some(reminder));
        assert!(Target::from_tag("something-else").is_none());
        assert_eq!(session.key(), "session:42");
        assert_eq!(reminder.key(), "reminder:4:99");
        assert_ne!(session.key(), reminder.key());
    }

    #[test]
    fn gate_dedupes_identical_notifications_and_rate_limits_bursts() {
        let mut gate = NotificationGate::default();
        assert!(gate.allow("session:1|Done", 10_000));
        // Same target and body is suppressed even after the rate interval.
        assert!(!gate.allow("session:1|Done", 12_000));
        // Another notification inside the minimum interval is suppressed.
        assert!(!gate.allow("session:2|Done", 11_000));
        // After the interval a different notification passes.
        assert!(gate.allow("session:2|Done", 13_000));
        // Once the dedupe window expires the same content may notify again.
        assert!(gate.allow("session:1|Done", 28_000));
    }

    #[test]
    fn gate_caps_bursts_per_minute() {
        let mut gate = NotificationGate::default();
        for index in 0..NotificationGate::MAX_PER_WINDOW {
            let at = 1_000 + index as u64 * 2_000;
            assert!(gate.allow(&format!("session:{index}|Done"), at));
        }
        assert!(!gate.allow("session:6|Done", 11_000));
        // Once the oldest entry falls outside the window a slot opens.
        assert!(gate.allow("session:6|Done", 61_001));
    }
}
