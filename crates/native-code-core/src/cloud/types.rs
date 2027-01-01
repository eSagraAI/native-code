//! Account data model: the identity profile and the observable service status.
use serde::{Deserialize, Serialize};

/// The identity claims the app keeps. Derived only from the IdP's ID token
/// and/or userinfo endpoint; never from local chats or usage.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloudProfile {
    pub sub: String,
    pub email: String,
    pub name: String,
    pub picture: Option<String>,
}

impl CloudProfile {
    /// The name shown in Settings and the sidebar.
    pub fn display_name(&self) -> String {
        let name = self.name.trim();
        if !name.is_empty() {
            return name.to_owned();
        }
        let email = self.email.trim();
        if !email.is_empty() {
            return email.to_owned();
        }
        "Native Code account".to_owned()
    }

    /// One or two uppercase initials for the round avatar fallback.
    pub fn initials(&self) -> String {
        initials_of(&self.name, &self.email)
    }

    /// A shortened subject for the Settings row; the full subject stays in the
    /// accessibility/tooltip copy.
    pub fn short_sub(&self) -> String {
        let sub = self.sub.trim();
        if sub.chars().count() > 18 {
            format!("{}…", sub.chars().take(8).collect::<String>())
        } else {
            sub.to_owned()
        }
    }
}

/// One or two uppercase initials from a display name, falling back to the
/// email's first character and finally `N`.
pub(super) fn initials_of(name: &str, email: &str) -> String {
    let name = name.trim();
    if !name.is_empty() {
        let mut words = name
            .split(|c: char| c.is_whitespace() || matches!(c, '.' | '_' | '-'))
            .filter(|word| !word.is_empty());
        let first = words.next().and_then(|word| word.chars().next());
        let second = words.next().and_then(|word| word.chars().next());
        return match (first, second) {
            (Some(first), Some(second)) => format!("{}{}", upper(first), upper(second)),
            (Some(first), None) => upper(first).to_string(),
            _ => "N".into(),
        };
    }
    let email = email.trim();
    if let Some(first) = email.chars().next() {
        return upper(first).to_string();
    }
    "N".into()
}

fn upper(value: char) -> char {
    value.to_uppercase().next().unwrap_or(value)
}

/// Current account state. `Error` is an actionable message shown inline; it
/// never blocks local features.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CloudStatus {
    SignedOut,
    SigningIn,
    SignedIn(CloudProfile, i64),
    Error(String),
}

impl CloudStatus {
    pub fn profile(&self) -> Option<&CloudProfile> {
        match self {
            Self::SignedIn(profile, _) => Some(profile),
            _ => None,
        }
    }

    pub fn expires_at_ms(&self) -> Option<i64> {
        match self {
            Self::SignedIn(_, expires_at_ms) => Some(*expires_at_ms),
            _ => None,
        }
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Error(message) => Some(message),
            _ => None,
        }
    }
}
