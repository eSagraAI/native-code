//! Tells which Bot a turn works for and whether anybody is in front of it.
use super::{
    place::{DockerReadiness, PolicyInput, Workplace},
    router::TurnOwner,
};
use crate::{
    agent::Settings,
    capabilities::EffectiveCapabilities,
    mono::{Mono, Roster},
};

/// The Bot behind a turn. Its own chats carry it; scheduled runs name it; the
/// roster knows the threads it started.
pub fn owner(session: i64, settings: &Settings, roster: Option<&Roster>) -> Option<Mono> {
    if let Some(context) = &settings.mono {
        return Some(context.mono.clone());
    }
    if let Some(id) = &settings.bot_owner {
        let saved = roster.and_then(|roster| roster.get(id)).cloned();
        // A Bot that cannot be read still gets a Bot's limits, not the user's.
        return Some(saved.unwrap_or_else(|| Mono {
            id: id.clone(),
            ..Default::default()
        }));
    }
    roster?.owner_of_session(session).cloned()
}

/// Somebody is in front of a turn only when it answers a message the user wrote
/// in the Bot's own chat.
pub fn unattended(settings: &Settings) -> bool {
    settings.mono.is_none() || settings.internal_message || settings.unattended
}

pub fn policy(
    session: i64,
    bot: &Mono,
    settings: &Settings,
    capabilities: EffectiveCapabilities,
    default: Workplace,
    sandbox_connected: bool,
) -> (TurnOwner, PolicyInput) {
    (
        TurnOwner {
            session,
            bot: bot.id.clone(),
            name: bot.label(),
        },
        PolicyInput {
            bot: bot.workplace,
            default,
            capabilities,
            unattended: unattended(settings),
            docker: DockerReadiness::Unknown,
            sandbox_connected,
            private_full: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::MonoContext;

    fn bot(id: &str) -> Mono {
        Mono {
            id: id.into(),
            name: id.into(),
            ..Default::default()
        }
    }

    #[test]
    fn only_the_users_own_message_in_the_bots_chat_is_attended() {
        let mut settings = Settings {
            mono: Some(MonoContext {
                mono: bot("ada"),
                root: Default::default(),
                executable: Default::default(),
            }),
            ..Default::default()
        };
        assert!(!unattended(&settings));
        settings.internal_message = true;
        assert!(unattended(&settings), "heartbeats, webhooks, delegations");
        settings.internal_message = false;
        settings.unattended = true;
        assert!(unattended(&settings), "messages from other apps");
        settings.unattended = false;
        settings.mono = None;
        assert!(unattended(&settings), "threads the Bot starts, automations");
    }

    #[test]
    fn scheduled_runs_and_started_threads_belong_to_their_bot() {
        let mut roster = Roster::default();
        let mut ada = bot("ada");
        ada.habit_sessions.push(7);
        roster.monos.push(ada);
        let mut settings = Settings::default();
        assert_eq!(owner(7, &settings, Some(&roster)).unwrap().id, "ada");
        assert!(owner(8, &settings, Some(&roster)).is_none());
        assert!(owner(8, &settings, None).is_none());
        settings.bot_owner = Some("ada".into());
        assert_eq!(owner(8, &settings, Some(&roster)).unwrap().name, "ada");
        settings.bot_owner = Some("gone".into());
        let unknown = owner(8, &settings, Some(&roster)).unwrap();
        assert!(unknown.workplace.is_default());
        // None of these fields survive in saved conversation settings.
        settings.unattended = true;
        let text = serde_json::to_string(&settings).unwrap();
        assert!(!text.contains("gone") && !text.contains("unattended"));
    }
}
