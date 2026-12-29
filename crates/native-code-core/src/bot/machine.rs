//! Where a Bot runs: this computer, or a machine paired in Connections. A Bot
//! keeps one identity, soul and memory wherever it runs, while its chats belong
//! to the place they happened in. Moving it parks those chats and brings back
//! the ones it already had at its destination.
use super::Bot;
use crate::{
    agent::Handoff,
    desktops::{BotWorkplace, Workplace},
    remote::parse_remote_path,
};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BotMachine {
    pub environment_id: String,
    /// Its name when it was chosen, for when the machine cannot be asked.
    pub name: String,
    /// The Bot's own folder there, as a `remote://` path, once it was opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// It may see and control that machine's desktop. The machine has to allow
    /// it too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub allow_computer: bool,
    /// Also when nobody is there: heartbeats, habits, webhooks and other Bots.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub computer_unattended: bool,
    /// It may see and control this computer from there, with somebody in front
    /// of its chat. Computer Use has to be on here too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub allow_this_pc: bool,
}

/// A thread's conversation at a place the Bot does not run in now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ParkedChat {
    /// `None` is this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<String>,
    pub thread: String,
    pub session_id: i64,
    pub seen_rows: usize,
    /// What it was about, until the thread goes on somewhere else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handoff: Option<Handoff>,
}

impl Bot {
    pub fn environment(&self) -> Option<&str> {
        self.machine
            .as_ref()
            .map(|machine| machine.environment_id.as_str())
    }

    /// Whether a project path is on the computer this Bot runs on.
    pub fn reaches(&self, project: &str) -> bool {
        parse_remote_path(project)
            .map(|path| path.environment_id)
            .as_deref()
            == self.environment()
    }

    /// The assigned projects it can work on from where it runs.
    pub fn reachable_projects(&self) -> impl Iterator<Item = &String> {
        self.projects.iter().filter(|path| self.reaches(path))
    }

    /// Its own folder where it runs. `None` until its machine has opened it.
    pub fn home(&self, root: &Path) -> Option<String> {
        match &self.machine {
            Some(machine) => machine.workspace.clone(),
            None => Some(self.workspace(root).to_string_lossy().into_owned()),
        }
    }

    pub fn may_use_machine_desktop(&self, unattended: bool) -> bool {
        self.machine.as_ref().is_some_and(|machine| {
            machine.allow_computer && (!unattended || machine.computer_unattended)
        })
    }

    /// What it may use of this computer's desktops while it runs elsewhere. The
    /// permissions it had as a local Bot do not follow it there.
    pub fn workplace_from_afar(&self) -> BotWorkplace {
        let allow_host = self
            .machine
            .as_ref()
            .is_some_and(|machine| machine.allow_this_pc);
        let place = if allow_host || self.workplace.place == Some(Workplace::Host) {
            Some(Workplace::Automatic)
        } else {
            self.workplace.place
        };
        BotWorkplace {
            place,
            allow_host,
            host_unattended: false,
        }
    }

    /// Moves the Bot. Each chat it leaves waits for its return, and chats it
    /// already had at the destination come back.
    pub fn move_to(&mut self, machine: Option<BotMachine>) {
        let from = self.environment().map(str::to_owned);
        let to = machine
            .as_ref()
            .map(|machine| machine.environment_id.clone());
        self.machine = machine;
        if from == to {
            return;
        }
        self.normalize_threads();
        let threads: Vec<String> = self
            .threads
            .iter()
            .map(|thread| thread.id.clone())
            .collect();
        for thread in threads {
            if let Some(session_id) = self.thread_session(&thread) {
                let seen_rows = self.thread_seen_rows(&thread);
                self.parked
                    .retain(|chat| chat.thread != thread || chat.environment_id != from);
                self.parked.push(ParkedChat {
                    environment_id: from.clone(),
                    thread: thread.clone(),
                    session_id,
                    seen_rows,
                    handoff: None,
                });
            }
            let back = self
                .parked
                .iter()
                .position(|chat| chat.thread == thread && chat.environment_id == to)
                .map(|at| self.parked.remove(at));
            self.set_thread_session(&thread, back.as_ref().map(|chat| chat.session_id));
            self.set_thread_seen_rows(&thread, back.map_or(0, |chat| chat.seen_rows));
        }
    }

    /// Leaves what a thread was about for the next place it goes on.
    pub fn hand_over(&mut self, thread: &str, handoff: Handoff) {
        for chat in self.parked.iter_mut().filter(|chat| chat.thread == thread) {
            chat.handoff = None;
        }
        if let Some(chat) = self.parked.iter_mut().rfind(|chat| chat.thread == thread) {
            chat.handoff = Some(handoff);
        }
    }

    pub fn handed_over(&self, thread: &str) -> Option<&Handoff> {
        self.parked
            .iter()
            .filter(|chat| chat.thread == thread)
            .find_map(|chat| chat.handoff.as_ref())
    }

    pub fn take_over(&mut self, thread: &str) {
        for chat in self.parked.iter_mut().filter(|chat| chat.thread == thread) {
            chat.handoff = None;
        }
    }

    pub(super) fn normalize_machine(&mut self) {
        if self
            .machine
            .as_ref()
            .is_some_and(|machine| machine.environment_id.is_empty())
        {
            self.machine = None;
        }
        let environment = self.environment().map(str::to_owned);
        if let Some(machine) = &mut self.machine {
            machine.name = machine.name.trim().chars().take(100).collect();
            if machine
                .workspace
                .as_deref()
                .and_then(parse_remote_path)
                .is_none_or(|path| path.environment_id != machine.environment_id)
            {
                machine.workspace = None;
            }
        }
        let threads: std::collections::HashSet<String> = self
            .threads
            .iter()
            .map(|thread| thread.id.clone())
            .collect();
        let mut seen = std::collections::HashSet::new();
        self.parked.retain(|chat| {
            chat.environment_id != environment
                && threads.contains(&chat.thread)
                && seen.insert((chat.environment_id.clone(), chat.thread.clone()))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::{Roster, MAIN_THREAD};

    fn mac() -> BotMachine {
        BotMachine {
            environment_id: "mac".into(),
            name: "MacBook".into(),
            workspace: Some("remote://mac/Users/ada/Native Code/Bots/b/workspace".into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_move_keeps_every_chat_and_returning_brings_them_back() {
        let mut roster = Roster::default();
        let id = roster.create(Vec::new()).id.clone();
        let bot = roster.get_mut(&id).unwrap();
        let side = bot.create_thread("Side").unwrap().id;
        bot.set_thread_session(MAIN_THREAD, Some(11));
        bot.set_thread_seen_rows(MAIN_THREAD, 4);
        bot.set_thread_session(&side, Some(12));

        bot.move_to(Some(mac()));
        assert_eq!(bot.thread_sessions().count(), 0);
        bot.set_thread_session(MAIN_THREAD, Some(-21));
        bot.set_thread_seen_rows(MAIN_THREAD, 9);

        let saved = serde_json::to_string(&roster.clone()).unwrap();
        let mut roster: Roster = serde_json::from_str(&saved).unwrap();
        roster.normalize();
        assert!(roster.of_session(-21).is_some());
        assert!(roster.of_session(11).is_none());
        assert_eq!(roster.owner_of_session(11).unwrap().id, id);

        let bot = roster.get_mut(&id).unwrap();
        bot.move_to(None);
        assert_eq!(bot.thread_session(MAIN_THREAD), Some(11));
        assert_eq!(bot.thread_seen_rows(MAIN_THREAD), 4);
        assert_eq!(bot.thread_session(&side), Some(12));

        bot.move_to(Some(mac()));
        assert_eq!(bot.thread_session(MAIN_THREAD), Some(-21));
        assert_eq!(bot.thread_seen_rows(MAIN_THREAD), 9);
        bot.normalize();
        assert_eq!(bot.parked.len(), 2);
    }

    #[test]
    fn permission_over_this_computer_does_not_follow_a_bot_elsewhere() {
        let mut bot = Bot {
            workplace: BotWorkplace {
                place: Some(Workplace::Host),
                allow_host: true,
                host_unattended: true,
            },
            ..Default::default()
        };
        bot.move_to(Some(mac()));
        let there = bot.workplace_from_afar();
        assert_eq!(there.place, Some(Workplace::Automatic));
        assert!(!there.host_permitted(Workplace::Automatic, false));

        bot.machine.as_mut().unwrap().allow_this_pc = true;
        let there = bot.workplace_from_afar();
        assert!(there.host_permitted(Workplace::Automatic, false));
        assert!(!there.host_permitted(Workplace::Automatic, true));

        bot.machine.as_mut().unwrap().allow_this_pc = false;
        bot.workplace.place = Some(Workplace::Off);
        assert_eq!(bot.workplace_from_afar().place, Some(Workplace::Off));
    }

    #[test]
    fn a_thread_takes_what_it_was_about_only_once() {
        let mut roster = Roster::default();
        let id = roster.create(Vec::new()).id.clone();
        let bot = roster.get_mut(&id).unwrap();
        bot.set_thread_session(MAIN_THREAD, Some(11));
        bot.move_to(Some(mac()));
        let handoff = Handoff {
            from: "codex".into(),
            brief: "Fixing the login".into(),
            ..Default::default()
        };
        bot.hand_over(MAIN_THREAD, handoff.clone());
        assert_eq!(bot.handed_over(MAIN_THREAD), Some(&handoff));
        bot.take_over(MAIN_THREAD);
        assert!(bot.handed_over(MAIN_THREAD).is_none());
    }

    #[test]
    fn a_bot_only_works_where_it_runs() {
        let root = Path::new("C:/data");
        let mut bot = Bot {
            id: "b".into(),
            projects: vec!["C:/work/app".into(), "remote://mac/Users/ada/site".into()],
            ..Default::default()
        };
        assert_eq!(bot.project(root, None).unwrap(), "C:/work/app");
        assert!(!bot.works_on(root, "remote://mac/Users/ada/site"));

        bot.move_to(Some(mac()));
        assert_eq!(
            bot.project(root, None).unwrap(),
            "remote://mac/Users/ada/site"
        );
        assert!(bot.project(root, Some("C:/work/app")).is_err());
        assert!(!bot.works_on(root, "C:/work/app"));
        assert!(!bot.works_on(root, "remote://other/Users/ada/site"));
        assert_eq!(
            bot.project(root, Some("workspace")).unwrap(),
            mac().workspace.unwrap()
        );
        bot.machine.as_mut().unwrap().workspace = None;
        assert!(bot.project(root, Some("workspace")).is_err());
    }

    #[test]
    fn the_desktop_there_needs_permission_and_a_second_one_when_unattended() {
        let mut bot = Bot::default();
        assert!(!bot.may_use_machine_desktop(false));
        bot.move_to(Some(mac()));
        assert!(!bot.may_use_machine_desktop(false));
        bot.machine.as_mut().unwrap().allow_computer = true;
        assert!(bot.may_use_machine_desktop(false));
        assert!(!bot.may_use_machine_desktop(true));
        bot.machine.as_mut().unwrap().computer_unattended = true;
        assert!(bot.may_use_machine_desktop(true));
    }

    #[test]
    fn rosters_saved_before_machines_read_as_this_computer() {
        let bot: Bot = serde_json::from_str(r#"{"id":"b","name":"Ada"}"#).unwrap();
        assert!(bot.machine.is_none() && bot.parked.is_empty());
        let text = serde_json::to_string(&bot).unwrap();
        assert!(!text.contains("machine") && !text.contains("parked"));
    }
}
