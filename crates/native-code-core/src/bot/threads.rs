//! Several conversation threads per Bot, grouped in folders.
//!
//! The first thread ([`MAIN_THREAD`]) is the Bot's original chat: its session,
//! read boundary and queued reports stay in the [`Bot`] fields they always
//! used, so rosters saved before threads existed (and surfaces that only know
//! one chat) keep working. It is the Bot's home, where rooms, heartbeats,
//! habits and webhooks land, so it can be renamed or moved but never archived.
//! Every other thread carries its own chat state in [`BotThread`].
use super::{
    delegation::{DelegationSide, DelegationStatus},
    new_id, Bot, Message, Roster,
};
use crate::time::now_ms;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAIN_THREAD: &str = "main";
/// Separates the Bot id from the thread id in a chat key. Bot ids are only
/// ASCII alphanumerics and '-', so it can never be part of one.
const KEY_SEPARATOR: char = '/';
pub const MAX_THREADS: usize = 200;
pub const MAX_THREAD_TITLE_CHARS: usize = 60;
pub const MAX_THREAD_FOLDERS: usize = 100;
pub const MAX_FOLDER_NAME_CHARS: usize = 40;
pub const MAX_PREVIEW_CHARS: usize = 160;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadStatus {
    #[default]
    Idle,
    Working,
    /// Waiting on the user: an approval or a question.
    Waiting,
    /// Stopped by a usage limit.
    Blocked,
}

impl ThreadStatus {
    pub fn id(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Blocked => "blocked",
        }
    }
    /// Maps a chat's avatar state (see `bloub.rs`) to what a thread records.
    pub fn from_bot_state(state: &str) -> Self {
        match state {
            "thinking" | "working" => Self::Working,
            "waiting" => Self::Waiting,
            "blocked" => Self::Blocked,
            _ => Self::Idle,
        }
    }
}

/// One conversation of a Bot. For [`MAIN_THREAD`] the session, read boundary
/// and pending reports below stay empty; use the [`Bot`] accessors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BotThread {
    pub id: String,
    /// Empty until the user or the first message names it.
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
    pub unread: u32,
    pub status: ThreadStatus,
    pub archived: bool,
    /// One line of the latest reply, so lists read without loading the chat.
    pub preview: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unavailable_session: Option<String>,
    pub seen_rows: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pending_reports: Vec<String>,
}

impl BotThread {
    pub fn is_main(&self) -> bool {
        self.id == MAIN_THREAD
    }
    /// The title shown to the user.
    pub fn label(&self) -> &str {
        if !self.title.is_empty() {
            &self.title
        } else if self.is_main() {
            "Main chat"
        } else {
            "New chat"
        }
    }
}

/// A folder of threads. Without `bot_id` it is global: every Bot can file
/// threads in it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ThreadFolder {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
}

impl ThreadFolder {
    pub fn global(&self) -> bool {
        self.bot_id.is_none()
    }
    fn visible_to(&self, bot: &str) -> bool {
        self.bot_id.as_deref().is_none_or(|owner| owner == bot)
    }
}

/// The runtime key of one thread's chat. The main thread's key is the Bot id.
pub fn chat_key(bot: &str, thread: &str) -> String {
    if thread == MAIN_THREAD || thread.is_empty() {
        bot.to_owned()
    } else {
        format!("{bot}{KEY_SEPARATOR}{thread}")
    }
}

/// Splits a chat key into its Bot id and thread id.
pub fn split_key(key: &str) -> (&str, &str) {
    key.split_once(KEY_SEPARATOR).unwrap_or((key, MAIN_THREAD))
}

/// The thread id stored on queued messages and launches: `None` is the main one.
pub fn stored_thread(thread: &str) -> Option<String> {
    (thread != MAIN_THREAD && !thread.is_empty()).then(|| thread.to_owned())
}

fn clean_line(text: &str, max: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

fn clean_folder_name(name: &str) -> Result<String, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let count = name.chars().count();
    if count == 0 {
        return Err("Folder name cannot be empty".into());
    }
    if count > MAX_FOLDER_NAME_CHARS {
        return Err(format!(
            "Folder name must be at most {MAX_FOLDER_NAME_CHARS} characters"
        ));
    }
    Ok(name)
}

fn clean_title(title: &str) -> Result<String, String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.chars().count() > MAX_THREAD_TITLE_CHARS {
        return Err(format!(
            "Thread title must be at most {MAX_THREAD_TITLE_CHARS} characters"
        ));
    }
    Ok(title)
}

impl Bot {
    /// Ensures the main thread exists and every stored field is consistent.
    pub(super) fn normalize_threads(&mut self) {
        let mut ids = HashSet::new();
        self.threads.retain(|thread| {
            !thread.id.is_empty()
                && thread
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && ids.insert(thread.id.clone())
        });
        if !ids.contains(MAIN_THREAD) {
            self.threads.insert(
                0,
                BotThread {
                    id: MAIN_THREAD.into(),
                    ..Default::default()
                },
            );
        }
        for thread in &mut self.threads {
            thread.title = clean_line(&thread.title, MAX_THREAD_TITLE_CHARS);
            thread.preview = clean_line(&thread.preview, MAX_PREVIEW_CHARS);
            if thread.is_main() {
                thread.archived = false;
                thread.session_id = None;
                thread.unavailable_session = None;
                thread.seen_rows = 0;
                thread.pending_reports.clear();
            }
        }
        if self
            .active_thread
            .as_deref()
            .is_some_and(|id| id == MAIN_THREAD || !self.is_live_thread(id))
        {
            self.active_thread = None;
        }
    }

    pub fn thread(&self, id: &str) -> Option<&BotThread> {
        self.threads.iter().find(|thread| thread.id == id)
    }
    pub fn thread_mut(&mut self, id: &str) -> Option<&mut BotThread> {
        self.threads.iter_mut().find(|thread| thread.id == id)
    }
    /// Whether the thread exists and takes messages.
    pub fn is_live_thread(&self, id: &str) -> bool {
        id == MAIN_THREAD || self.thread(id).is_some_and(|thread| !thread.archived)
    }
    /// Threads that are not archived, the main one first.
    pub fn live_threads(&self) -> impl Iterator<Item = &BotThread> {
        self.threads.iter().filter(|thread| !thread.archived)
    }
    /// The thread the Bot's chat shows.
    pub fn selected_thread(&self) -> &str {
        self.active_thread
            .as_deref()
            .filter(|id| self.is_live_thread(id))
            .unwrap_or(MAIN_THREAD)
    }
    /// The chat key of the thread the Bot's chat shows.
    pub fn selected_key(&self) -> String {
        chat_key(&self.id, self.selected_thread())
    }
    /// Where work addressed to `requested` goes now: that thread while it takes
    /// messages, otherwise the main one.
    pub fn route_thread<'a>(&self, requested: Option<&'a str>) -> &'a str {
        requested
            .filter(|id| self.is_live_thread(id))
            .unwrap_or(MAIN_THREAD)
    }
    pub fn thread_session(&self, id: &str) -> Option<i64> {
        if id == MAIN_THREAD {
            self.session_id
        } else {
            self.thread(id).and_then(|thread| thread.session_id)
        }
    }
    pub fn set_thread_session(&mut self, id: &str, session: Option<i64>) {
        if id == MAIN_THREAD {
            self.session_id = session;
        } else if let Some(thread) = self.thread_mut(id) {
            thread.session_id = session;
        }
    }
    pub fn thread_unavailable(&self, id: &str) -> Option<&str> {
        if id == MAIN_THREAD {
            self.unavailable_session.as_deref()
        } else {
            self.thread(id)
                .and_then(|thread| thread.unavailable_session.as_deref())
        }
    }
    /// The thread whose conversation is `session`.
    pub fn thread_of_session(&self, session: i64) -> Option<&str> {
        if self.session_id == Some(session) {
            return Some(MAIN_THREAD);
        }
        self.threads
            .iter()
            .find(|thread| thread.session_id == Some(session))
            .map(|thread| thread.id.as_str())
    }
    /// Every thread's conversation, including archived threads'.
    pub fn thread_sessions(&self) -> impl Iterator<Item = i64> + '_ {
        self.session_id
            .into_iter()
            .chain(self.threads.iter().filter_map(|thread| thread.session_id))
    }
    pub fn thread_seen_rows(&self, id: &str) -> usize {
        if id == MAIN_THREAD {
            self.seen_rows
        } else {
            self.thread(id).map_or(0, |thread| thread.seen_rows)
        }
    }
    pub fn set_thread_seen_rows(&mut self, id: &str, rows: usize) {
        if id == MAIN_THREAD {
            self.seen_rows = rows;
        } else if let Some(thread) = self.thread_mut(id) {
            thread.seen_rows = rows;
        }
    }
    /// Reports and cards waiting to be written into a thread's chat.
    pub fn thread_reports_mut(&mut self, id: &str) -> &mut Vec<String> {
        if id == MAIN_THREAD {
            return &mut self.pending_reports;
        }
        match self.threads.iter().position(|thread| thread.id == id) {
            Some(index) => &mut self.threads[index].pending_reports,
            None => &mut self.pending_reports,
        }
    }
    /// The thread a queued message is delivered to. Internal work addressed to
    /// a thread that no longer takes messages goes to the main one; the user's
    /// own message waits in the thread where it was typed.
    pub fn message_thread<'a>(&self, message: &'a Message) -> &'a str {
        let requested = message.thread.as_deref();
        match requested {
            Some(id) if !message.internal && self.thread(id).is_some() => id,
            _ => self.route_thread(requested),
        }
    }
    /// The Bot as one thread's chat sees it: that thread's conversation and
    /// only the messages queued for it.
    pub fn for_thread(&self, id: &str) -> Bot {
        let mut view = self.clone();
        view.session_id = self.thread_session(id);
        view.seen_rows = self.thread_seen_rows(id);
        view.outbox
            .retain(|message| self.message_thread(message) == id);
        view
    }
    /// Resolves a thread by id or by unique case-insensitive title.
    pub fn find_thread(&self, target: &str) -> Result<&BotThread, String> {
        let target = target.trim();
        if let Some(thread) = self.thread(target) {
            return Ok(thread);
        }
        let named: Vec<_> = self
            .threads
            .iter()
            .filter(|thread| thread.label().eq_ignore_ascii_case(target))
            .collect();
        match named.as_slice() {
            [thread] => Ok(thread),
            [] => Err(format!("Thread not found: {target}")),
            _ => Err(format!(
                "More than one thread is named {target}; use its id instead"
            )),
        }
    }
    pub fn create_thread(&mut self, title: &str) -> Result<BotThread, String> {
        let title = clean_title(title)?;
        self.normalize_threads();
        if self.threads.len() >= MAX_THREADS {
            return Err(format!("A Bot can have at most {MAX_THREADS} threads"));
        }
        let now = now_ms();
        let thread = BotThread {
            id: new_id(),
            title,
            created_at: now,
            updated_at: now,
            ..Default::default()
        };
        self.threads.push(thread.clone());
        Ok(thread)
    }
    pub fn rename_thread(&mut self, target: &str, title: &str) -> Result<BotThread, String> {
        let title = clean_title(title)?;
        if title.is_empty() {
            return Err("Thread title cannot be empty".into());
        }
        let id = self.find_thread(target)?.id.clone();
        let thread = self.thread_mut(&id).ok_or("Thread not found")?;
        thread.title = title;
        Ok(thread.clone())
    }
    /// Archives or restores a thread. Archiving keeps its history; its queued
    /// internal messages move to the main thread so nothing waits forever.
    pub fn set_thread_archived(
        &mut self,
        target: &str,
        archived: bool,
    ) -> Result<BotThread, String> {
        let id = self.find_thread(target)?.id.clone();
        if id == MAIN_THREAD && archived {
            return Err("The main thread cannot be archived".into());
        }
        if archived {
            for message in &mut self.outbox {
                if message.internal && message.thread_id() == id {
                    message.thread = None;
                }
            }
            // A delegation still waiting in the queue moves with its message.
            for record in &mut self.delegations {
                if record.status == DelegationStatus::Sent
                    && record.side == DelegationSide::Incoming
                    && record.bot_thread_id() == id
                {
                    record.bot_thread = None;
                }
            }
            if self.active_thread.as_deref() == Some(id.as_str()) {
                self.active_thread = None;
            }
            let reports = std::mem::take(self.thread_reports_mut(&id));
            self.pending_reports.extend(reports);
        }
        let thread = self.thread_mut(&id).ok_or("Thread not found")?;
        thread.archived = archived;
        if archived {
            thread.status = ThreadStatus::Idle;
            thread.unread = 0;
        }
        Ok(thread.clone())
    }
    /// Selects the thread the Bot's chat shows.
    pub fn select_thread(&mut self, id: &str) -> bool {
        if !self.is_live_thread(id) || self.selected_thread() == id {
            return false;
        }
        self.active_thread = stored_thread(id);
        true
    }
}

impl Roster {
    /// Drops invalid folders and unfiles threads whose folder is gone.
    pub fn normalize_thread_folders(&mut self) {
        let bots: HashSet<&str> = self.bots.iter().map(|bot| bot.id.as_str()).collect();
        let mut ids = HashSet::new();
        self.thread_folders.retain_mut(|folder| {
            folder.name = clean_line(&folder.name, MAX_FOLDER_NAME_CHARS);
            !folder.name.is_empty()
                && !folder.id.is_empty()
                && folder
                    .bot_id
                    .as_deref()
                    .is_none_or(|bot| bots.contains(bot))
                && ids.insert(folder.id.clone())
        });
        let folders = &self.thread_folders;
        for bot in &mut self.bots {
            for thread in &mut bot.threads {
                if thread.folder.as_deref().is_some_and(|id| {
                    !folders
                        .iter()
                        .any(|folder| folder.id == id && folder.visible_to(&bot.id))
                }) {
                    thread.folder = None;
                }
            }
            bot.collapsed_folders
                .retain(|id| folders.iter().any(|folder| &folder.id == id));
        }
    }
    /// The folders a Bot can file threads in: global ones and its own.
    pub fn folders_for<'a>(&'a self, bot: &'a str) -> impl Iterator<Item = &'a ThreadFolder> {
        self.thread_folders
            .iter()
            .filter(move |folder| folder.visible_to(bot))
    }
    /// Resolves an optional folder id/name visible to the Bot. Empty values
    /// mean "no folder".
    pub fn resolve_folder(
        &self,
        bot: &str,
        target: Option<&str>,
    ) -> Result<Option<String>, String> {
        let Some(target) = target.map(str::trim).filter(|target| !target.is_empty()) else {
            return Ok(None);
        };
        self.folders_for(bot)
            .find(|folder| folder.id == target)
            .or_else(|| {
                self.folders_for(bot)
                    .find(|folder| folder.name.eq_ignore_ascii_case(target))
            })
            .map(|folder| Some(folder.id.clone()))
            .ok_or_else(|| format!("Folder not found: {target}"))
    }
    /// A name must be unique among the folders any one Bot can see.
    fn check_folder_name(
        &self,
        scope: Option<&str>,
        name: &str,
        exclude: Option<&str>,
    ) -> Result<String, String> {
        let name = clean_folder_name(name)?;
        let taken = self.thread_folders.iter().any(|folder| {
            exclude != Some(folder.id.as_str())
                && folder.name.eq_ignore_ascii_case(&name)
                && (scope.is_none() || folder.bot_id.is_none() || folder.bot_id.as_deref() == scope)
        });
        if taken {
            return Err(format!("A folder named {name} already exists"));
        }
        Ok(name)
    }
    /// Creates a folder for one Bot, or a global one when `bot` is `None`.
    pub fn create_folder(&mut self, bot: Option<&str>, name: &str) -> Result<ThreadFolder, String> {
        if let Some(bot) = bot {
            self.get(bot).ok_or("Bot not found")?;
        }
        let name = self.check_folder_name(bot, name, None)?;
        if self.thread_folders.len() >= MAX_THREAD_FOLDERS {
            return Err(format!(
                "A roster can have at most {MAX_THREAD_FOLDERS} thread folders"
            ));
        }
        let folder = ThreadFolder {
            id: new_id(),
            name,
            bot_id: bot.map(str::to_owned),
        };
        self.thread_folders.push(folder.clone());
        Ok(folder)
    }
    pub fn rename_folder(
        &mut self,
        bot: &str,
        target: &str,
        name: &str,
    ) -> Result<ThreadFolder, String> {
        let id = self
            .resolve_folder(bot, Some(target))?
            .ok_or("Choose a folder")?;
        let index = self
            .thread_folders
            .iter()
            .position(|folder| folder.id == id)
            .ok_or("Folder not found")?;
        let scope = self.thread_folders[index].bot_id.clone();
        let name = self.check_folder_name(scope.as_deref(), name, Some(&id))?;
        self.thread_folders[index].name = name;
        Ok(self.thread_folders[index].clone())
    }
    /// Deletes a folder; its threads become unfiled, never archived or deleted.
    pub fn delete_folder(&mut self, bot: &str, target: &str) -> Result<ThreadFolder, String> {
        let id = self
            .resolve_folder(bot, Some(target))?
            .ok_or("Choose a folder")?;
        let index = self
            .thread_folders
            .iter()
            .position(|folder| folder.id == id)
            .ok_or("Folder not found")?;
        let folder = self.thread_folders.remove(index);
        self.normalize_thread_folders();
        Ok(folder)
    }
    pub fn create_thread(
        &mut self,
        bot: &str,
        title: &str,
        folder: Option<&str>,
    ) -> Result<BotThread, String> {
        let folder = self.resolve_folder(bot, folder)?;
        let bot = self.get_mut(bot).ok_or("Bot not found")?;
        let id = bot.create_thread(title)?.id;
        let thread = bot.thread_mut(&id).ok_or("Thread not found")?;
        thread.folder = folder;
        Ok(thread.clone())
    }
    /// Files a thread in a folder (id or name), or unfiles it with `None`.
    pub fn move_thread(
        &mut self,
        bot: &str,
        target: &str,
        folder: Option<&str>,
    ) -> Result<BotThread, String> {
        let folder = self.resolve_folder(bot, folder)?;
        let bot = self.get_mut(bot).ok_or("Bot not found")?;
        bot.normalize_threads();
        let id = bot.find_thread(target)?.id.clone();
        let thread = bot.thread_mut(&id).ok_or("Thread not found")?;
        thread.folder = folder;
        Ok(thread.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn message(id: &str, thread: Option<&str>, internal: bool) -> Message {
        Message {
            id: id.into(),
            text: id.into(),
            sent_at: None,
            internal,
            unattended: false,
            error: None,
            attachments: Vec::new(),
            delegation: None,
            room: None,
            thread: thread.map(str::to_owned),
            mode: crate::delivery::SendMode::Queue,
            delivery: crate::delivery::DeliveryStatus::Queued,
            telegram: None,
        }
    }

    fn store() -> (tempfile::TempDir, Store) {
        let temp = tempfile::tempdir().unwrap();
        let store = Store::open(&temp.path().join("native.sqlite")).unwrap();
        (temp, store)
    }

    fn roster_with(names: &[&str]) -> (Roster, Vec<String>) {
        let mut roster = Roster::default();
        let ids = names
            .iter()
            .map(|name| {
                let id = roster.create(Vec::new()).id.clone();
                roster.get_mut(&id).unwrap().name = (*name).to_owned();
                id
            })
            .collect();
        (roster, ids)
    }

    #[test]
    fn a_saved_single_chat_becomes_the_main_thread() {
        let (_temp, store) = store();
        store
            .save_setting(
                "bot-roster",
                r#"{"bots":[{"id":"atlas","name":"Atlas","sessionId":7,"seenRows":4,"mascot":"ghost","color":1}],"hidden_sessions":[7]}"#,
            )
            .unwrap();
        let roster = Roster::load(&store).unwrap();
        let bot = roster.get("atlas").unwrap();
        assert_eq!(bot.threads.len(), 1);
        assert_eq!(bot.threads[0].id, MAIN_THREAD);
        assert_eq!(bot.threads[0].label(), "Main chat");
        assert_eq!(bot.selected_thread(), MAIN_THREAD);
        assert_eq!(bot.thread_session(MAIN_THREAD), Some(7));
        assert_eq!(bot.thread_seen_rows(MAIN_THREAD), 4);
        assert_eq!(bot.selected_key(), "atlas");
        // Saving and loading again changes nothing.
        roster.save(&store).unwrap();
        let again = Roster::load(&store).unwrap();
        assert_eq!(again.get("atlas").unwrap().threads, bot.threads);
        assert_eq!(again.get("atlas").unwrap().session_id, Some(7));
    }

    #[test]
    fn threads_keep_their_own_chat_state_and_survive_a_reload() {
        let (_temp, store) = store();
        let (mut roster, ids) = roster_with(&["Atlas"]);
        let bot_id = ids[0].clone();
        let thread = roster
            .create_thread(&bot_id, "  Release   notes ", None)
            .unwrap();
        assert_eq!(thread.title, "Release notes");
        let bot = roster.get_mut(&bot_id).unwrap();
        bot.set_thread_session(MAIN_THREAD, Some(1));
        bot.set_thread_session(&thread.id, Some(2));
        bot.set_thread_seen_rows(&thread.id, 9);
        bot.thread_reports_mut(&thread.id).push("report".into());
        bot.outbox = vec![
            message("home", None, false),
            message("side", Some(&thread.id), false),
        ];
        assert!(bot.select_thread(&thread.id));
        roster.save(&store).unwrap();

        let roster = Roster::load(&store).unwrap();
        let bot = roster.get(&bot_id).unwrap();
        assert_eq!(bot.selected_thread(), thread.id);
        assert_eq!(bot.selected_key(), format!("{bot_id}/{}", thread.id));
        assert_eq!(
            split_key(&bot.selected_key()),
            (bot_id.as_str(), thread.id.as_str())
        );
        assert_eq!(bot.thread_of_session(2), Some(thread.id.as_str()));
        assert_eq!(bot.thread_of_session(1), Some(MAIN_THREAD));
        assert_eq!(bot.thread_sessions().collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(
            roster.of_session(2).map(|m| m.id.as_str()),
            Some(bot_id.as_str())
        );
        assert_eq!(
            roster.owner_of_session(2).map(|m| m.id.as_str()),
            Some(bot_id.as_str())
        );
        let view = bot.for_thread(&thread.id);
        assert_eq!(view.session_id, Some(2));
        assert_eq!(view.seen_rows, 9);
        assert_eq!(view.outbox.len(), 1);
        assert_eq!(view.outbox[0].id, "side");
        assert_eq!(bot.for_thread(MAIN_THREAD).outbox[0].id, "home");
        assert_eq!(
            bot.thread(&thread.id).unwrap().pending_reports,
            vec!["report"]
        );
    }

    #[test]
    fn archiving_a_thread_reroutes_internal_work_to_the_main_thread() {
        let (mut roster, ids) = roster_with(&["Atlas"]);
        let bot = ids[0].clone();
        let thread = roster.create_thread(&bot, "Side", None).unwrap();
        let bot = roster.get_mut(&bot).unwrap();
        bot.select_thread(&thread.id);
        bot.outbox = vec![
            message("internal", Some(&thread.id), true),
            message("mine", Some(&thread.id), false),
        ];
        bot.thread_reports_mut(&thread.id).push("report".into());
        assert!(bot.set_thread_archived(MAIN_THREAD, true).is_err());
        assert!(bot.set_thread_archived("side", true).unwrap().archived);
        assert_eq!(bot.selected_thread(), MAIN_THREAD);
        assert_eq!(bot.route_thread(Some(&thread.id)), MAIN_THREAD);
        assert_eq!(bot.outbox[0].thread, None);
        // The user's own unsent message stays with its thread for a restore.
        assert_eq!(bot.outbox[1].thread.as_deref(), Some(thread.id.as_str()));
        assert_eq!(bot.pending_reports, vec!["report"]);
        assert!(!bot.select_thread(&thread.id));
        assert!(!bot.set_thread_archived(&thread.id, false).unwrap().archived);
        assert!(bot.select_thread(&thread.id));
    }

    #[test]
    fn folders_are_per_bot_or_global_and_deleting_one_only_unfiles() {
        let (mut roster, ids) = roster_with(&["Atlas", "Marea"]);
        let (atlas, marea) = (ids[0].clone(), ids[1].clone());
        let global = roster.create_folder(None, "Shared").unwrap();
        let own = roster.create_folder(Some(&atlas), "Releases").unwrap();
        // Another Bot may reuse a per-Bot name, but never a global one.
        roster.create_folder(Some(&marea), "Releases").unwrap();
        assert!(roster.create_folder(Some(&marea), "shared").is_err());
        assert!(roster.create_folder(None, "releases").is_err());
        assert!(roster.create_folder(Some(&atlas), "  ").is_err());

        let thread = roster
            .create_thread(&atlas, "One", Some("releases"))
            .unwrap();
        assert_eq!(thread.folder.as_deref(), Some(own.id.as_str()));
        assert!(roster
            .move_thread(&marea, MAIN_THREAD, Some(&own.id))
            .is_err());
        let moved = roster.move_thread(&atlas, "one", Some("Shared")).unwrap();
        assert_eq!(moved.folder.as_deref(), Some(global.id.as_str()));
        roster
            .move_thread(&marea, MAIN_THREAD, Some("Shared"))
            .unwrap();

        roster.rename_folder(&atlas, &global.id, "Common").unwrap();
        roster.delete_folder(&atlas, "Common").unwrap();
        assert_eq!(
            roster
                .get(&atlas)
                .unwrap()
                .thread(&thread.id)
                .unwrap()
                .folder,
            None
        );
        assert_eq!(roster.get(&marea).unwrap().threads[0].folder, None);
        assert!(
            !roster
                .get(&atlas)
                .unwrap()
                .thread(&thread.id)
                .unwrap()
                .archived
        );
        assert_eq!(roster.folders_for(&atlas).count(), 1);

        // Deleting a Bot drops its own folders.
        roster.bots.retain(|bot| bot.id != atlas);
        roster.normalize();
        assert!(roster
            .thread_folders
            .iter()
            .all(|f| f.bot_id.as_deref() != Some(&atlas)));
    }

    #[test]
    fn titles_and_targets_are_validated() {
        let (mut roster, ids) = roster_with(&["Atlas"]);
        let bot = ids[0].clone();
        assert!(roster
            .create_thread(&bot, &"x".repeat(MAX_THREAD_TITLE_CHARS + 1), None)
            .is_err());
        assert!(roster.create_thread("nobody", "One", None).is_err());
        assert!(roster.create_thread(&bot, "One", Some("missing")).is_err());
        let first = roster.create_thread(&bot, "Twin", None).unwrap();
        roster.create_thread(&bot, "twin", None).unwrap();
        let bot = roster.get_mut(&bot).unwrap();
        assert!(bot.find_thread("Twin").is_err());
        assert_eq!(bot.find_thread(&first.id).unwrap().id, first.id);
        assert!(bot.rename_thread(&first.id, "  ").is_err());
        assert_eq!(
            bot.rename_thread(MAIN_THREAD, "Home").unwrap().label(),
            "Home"
        );
    }
}
