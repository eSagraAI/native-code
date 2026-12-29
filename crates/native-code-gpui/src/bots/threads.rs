//! Several conversation threads per Bot: which chat is which, what their
//! lists show, and the actions that create, select and archive them.
//!
//! Loaded chats are keyed by [`chat_key`]: the Bot id for its main thread and
//! `bot/thread` for the others, so two threads of one Bot answer side by side.
use super::*;
use native_code_core::bot::threads::{BotThread, MAX_PREVIEW_CHARS, ThreadFolder, ThreadStatus};
use native_code_core::transcript::Row;
use serde_json::{Value, json};

/// Longest title taken from a thread's first message.
const AUTO_TITLE_CHARS: usize = 40;

/// The title of the session behind a thread, as notifications show it.
pub(super) fn session_title(bot: &Bot, thread: &str) -> String {
    match bot.thread(thread) {
        Some(found) if thread != MAIN_THREAD => format!("{} · {}", bot.label(), found.label()),
        _ => bot.label(),
    }
}

fn one_line(text: &str, max: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

fn preview_of(rows: &[Row]) -> Option<String> {
    rows.iter()
        .rev()
        .find(|row| (row.role == "user" || row.role == "assistant") && !row.text.trim().is_empty())
        .map(|row| one_line(&row.text, MAX_PREVIEW_CHARS))
}

pub(super) fn unseen_replies(rows: &[Row], seen: usize) -> usize {
    rows.iter()
        .skip(seen)
        .filter(|row| row.role == "assistant" && row.first && !row.text.trim().is_empty())
        .count()
}

fn folder_view(folder: &ThreadFolder) -> Value {
    json!({
        "id": folder.id,
        "name": folder.name,
        "global": folder.global(),
        "botId": folder.bot_id,
    })
}

/// A thread as app actions report it. Previews of another Bot's chat stay out.
fn thread_view(roster: &Roster, bot: &str, thread: &BotThread, own: bool) -> Value {
    let folder = thread.folder.as_deref().and_then(|id| {
        roster
            .folders_for(bot)
            .find(|folder| folder.id == id)
            .map(|folder| folder.name.clone())
    });
    json!({
        "id": thread.id,
        "title": thread.label(),
        "main": thread.is_main(),
        "folderId": thread.folder,
        "folder": folder,
        "archived": thread.archived,
        "status": thread.status.id(),
        "unread": thread.unread,
        "preview": own.then_some(&thread.preview),
        "createdAt": thread.created_at,
        "updatedAt": thread.updated_at,
    })
}

impl Bots {
    /// The chat key of the Bot thread that runs `session`; the main thread for
    /// habit runs and anything else.
    pub(super) fn caller_key(&self, bot: &str, session: i64) -> String {
        let thread = self
            .roster
            .get(bot)
            .and_then(|bot| bot.thread_of_session(session))
            .unwrap_or(MAIN_THREAD);
        chat_key(bot, thread)
    }

    /// `bots.threads.*`: `id` names a Bot (the caller by default), `thread` a
    /// thread by id or unique title, `folder` a folder by id or name.
    pub(super) fn thread_action(
        &mut self,
        caller: &str,
        caller_thread: &str,
        action: &str,
        input: &Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let text = |key: &str| input.get(key).and_then(Value::as_str);
        let bot_id = text("id")
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or(caller)
            .to_owned();
        let own = bot_id == caller;
        let bot = self
            .roster
            .get(&bot_id)
            .ok_or_else(|| format!("Bot not found: {bot_id}"))?;
        if bot.archived && !matches!(action, "list" | "folders.list") {
            return Err("This Bot is archived; restore it before changing its threads".into());
        }
        let folder = text("folder");
        let target = text("thread").unwrap_or_default();
        match action {
            "list" => {
                let include = input.get("includeArchived").and_then(Value::as_bool) == Some(true);
                let threads: Vec<_> = bot
                    .threads
                    .iter()
                    .filter(|thread| include || !thread.archived)
                    .map(|thread| thread_view(&self.roster, &bot_id, thread, own))
                    .collect();
                let folders: Vec<_> = self.roster.folders_for(&bot_id).map(folder_view).collect();
                Ok(json!({"threads": threads, "folders": folders}))
            }
            "create" => {
                let thread =
                    self.add_thread(&bot_id, text("title").unwrap_or_default(), folder, cx)?;
                Ok(thread_view(&self.roster, &bot_id, &thread, own))
            }
            "rename" => {
                let title = text("title").unwrap_or_default().to_owned();
                let thread = self.retitle_thread(&bot_id, target, &title, cx)?;
                Ok(thread_view(&self.roster, &bot_id, &thread, own))
            }
            "archive" => {
                let archived = input.get("archived").and_then(Value::as_bool) != Some(false);
                if archived && own && bot.find_thread(target)?.id == caller_thread {
                    return Err("A Bot cannot archive the thread it is replying in".into());
                }
                let thread = self.archive_thread(&bot_id, target, archived, cx)?;
                Ok(thread_view(&self.roster, &bot_id, &thread, own))
            }
            "move" => {
                let thread = self.file_thread(&bot_id, target, folder, cx)?;
                Ok(thread_view(&self.roster, &bot_id, &thread, own))
            }
            "folders.list" => Ok(json!(
                self.roster
                    .folders_for(&bot_id)
                    .map(folder_view)
                    .collect::<Vec<_>>()
            )),
            "folders.create" => {
                let global = input.get("global").and_then(Value::as_bool) == Some(true);
                let created = self.roster.create_folder(
                    (!global).then_some(bot_id.as_str()),
                    text("name").unwrap_or_default(),
                )?;
                self.save(cx);
                Ok(folder_view(&created))
            }
            "folders.rename" => {
                let renamed = self.roster.rename_folder(
                    &bot_id,
                    folder.unwrap_or_default(),
                    text("newName").unwrap_or_default(),
                )?;
                self.save(cx);
                Ok(folder_view(&renamed))
            }
            "folders.delete" => {
                let deleted = self
                    .roster
                    .delete_folder(&bot_id, folder.unwrap_or_default())?;
                self.save(cx);
                Ok(folder_view(&deleted))
            }
            _ => Err(format!("Unknown action: bots.threads.{action}")),
        }
    }

    /// The chat key of the thread a Bot shows.
    pub(crate) fn selected_key(&self, bot: &str) -> String {
        self.roster
            .get(bot)
            .map_or_else(|| bot.to_owned(), Bot::selected_key)
    }

    /// The chat of the thread a Bot shows, without opening it.
    pub(crate) fn selected_chat(&self, bot: &str) -> Option<Entity<Conversation>> {
        self.chats.get(&self.selected_key(bot)).cloned()
    }

    /// Every loaded chat of one Bot, with its key.
    pub(super) fn bot_chats<'a>(
        &'a self,
        bot: &'a str,
    ) -> impl Iterator<Item = (&'a String, &'a Entity<Conversation>)> {
        self.chats
            .iter()
            .filter(move |(key, _)| split_key(key).0 == bot)
    }

    /// Whether any of the Bot's chats is loaded.
    pub(crate) fn bot_loaded(&self, bot: &str) -> bool {
        self.bot_chats(bot).next().is_some()
    }

    /// Stops the open turn of every thread of a Bot.
    pub(crate) fn stop_bot(&mut self, bot: &str, cx: &mut Context<Self>) {
        let chats: Vec<_> = self.bot_chats(bot).map(|(_, chat)| chat.clone()).collect();
        for chat in chats {
            chat.update(cx, |view, cx| view.stop_if_busy(cx));
        }
    }

    /// Whether any of the Bot's threads is answering.
    pub(crate) fn bot_busy(&self, bot: &str, cx: &App) -> bool {
        self.bot_chats(bot).any(|(_, chat)| chat.read(cx).busy)
    }

    /// The Bot's mascot state across its threads: the thread that most needs
    /// the user wins.
    pub(crate) fn bot_state_of(&self, bot: &str, cx: &App) -> &'static str {
        const ORDER: [&str; 5] = ["waiting", "blocked", "working", "thinking", "done"];
        let states: Vec<_> = self
            .bot_chats(bot)
            .map(|(_, chat)| chat.read(cx).bot_state())
            .collect();
        ORDER
            .into_iter()
            .find(|state| states.contains(state))
            .unwrap_or("idle")
    }

    /// Stops and unloads every chat of a Bot.
    pub(super) fn drop_bot_chats(&mut self, bot: &str, cx: &mut Context<Self>) {
        let keys: Vec<String> = self.bot_chats(bot).map(|(key, _)| key.clone()).collect();
        for key in keys {
            self.drop_chat(&key, cx);
        }
    }

    pub(super) fn drop_chat(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(view) = self.chats.remove(key) {
            view.update(cx, |view, cx| view.bot_stop(cx));
        }
        self.inflight.remove(key);
    }

    /// The thread on screen for the active Bot.
    pub(super) fn viewing_thread(&self, bot: &Bot, thread: &str) -> bool {
        self.active.as_deref() == Some(bot.id.as_str()) && bot.selected_thread() == thread
    }

    /// Unseen replies of one thread: counted live while its chat is loaded,
    /// else as last recorded.
    pub(crate) fn thread_unread(&self, bot: &Bot, thread: &str, cx: &App) -> usize {
        if self.viewing_thread(bot, thread) {
            return 0;
        }
        match self.chats.get(&chat_key(&bot.id, thread)) {
            Some(chat) => unseen_replies(chat.read(cx).bot_rows(cx), bot.thread_seen_rows(thread)),
            None => bot.thread(thread).map_or(0, |found| found.unread as usize),
        }
    }

    /// How a thread stands now: the live chat while loaded, else as recorded.
    pub(crate) fn thread_state(&self, bot: &Bot, thread: &str, cx: &App) -> &'static str {
        match self.chats.get(&chat_key(&bot.id, thread)) {
            Some(chat) => chat.read(cx).bot_state(),
            None => "idle",
        }
    }

    /// Records what thread lists show for the chat `key`, so they read without
    /// loading it. Returns whether anything changed.
    pub(super) fn sync_thread_meta(&mut self, key: &str, cx: &App) -> bool {
        let (bot_id, thread) = split_key(key);
        let Some(chat) = self.chats.get(key) else {
            return false;
        };
        let view = chat.read(cx);
        let Some(bot) = self.roster.get(bot_id) else {
            return false;
        };
        let status = ThreadStatus::from_bot_state(view.bot_state());
        let settled = !view.busy && view.bot_history_ready();
        let rows = view.bot_rows(cx);
        let preview = settled.then(|| preview_of(rows)).flatten();
        let unread = settled.then(|| {
            if self.viewing_thread(bot, thread) {
                0
            } else {
                unseen_replies(rows, bot.thread_seen_rows(thread)) as u32
            }
        });
        let title = (thread != MAIN_THREAD)
            .then(|| {
                rows.iter()
                    .find(|row| row.role == "user" && !row.text.trim().is_empty())
                    .map(|row| one_line(&row.text, AUTO_TITLE_CHARS))
            })
            .flatten();
        let Some(found) = self
            .roster
            .get_mut(bot_id)
            .and_then(|bot| bot.thread_mut(thread))
        else {
            return false;
        };
        let mut changed = false;
        if found.status != status {
            found.status = status;
            changed = true;
        }
        if let Some(preview) = preview
            && found.preview != preview
        {
            found.preview = preview;
            found.updated_at = native_code_core::time::now_ms();
            changed = true;
        }
        if let Some(unread) = unread
            && found.unread != unread
        {
            found.unread = unread;
            changed = true;
        }
        if found.title.is_empty()
            && let Some(title) = title
        {
            found.title = title;
            changed = true;
        }
        changed
    }

    /// Shows one thread of a Bot, as opening the Bot does.
    pub(crate) fn select_thread(
        &mut self,
        bot: &str,
        thread: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bot_record) = self.roster.get_mut(bot) else {
            return;
        };
        if bot_record.archived || !bot_record.is_live_thread(thread) {
            return;
        }
        bot_record.select_thread(thread);
        self.settings = None;
        self.profile = None;
        self.profile_restore = None;
        self.menu = None;
        self.picker = None;
        self.open(bot, window, cx);
        self.changed(cx);
    }

    /// Shows one thread of a Bot in the dock: the workspace stays on whatever
    /// it was showing.
    pub(crate) fn dock_select_thread(&mut self, bot: &str, thread: &str, cx: &mut Context<Self>) {
        let Some(record) = self.roster.get_mut(bot) else {
            return;
        };
        if record.archived || !record.is_live_thread(thread) {
            return;
        }
        record.select_thread(thread);
        let key = record.selected_key();
        self.ensure_chat(&key, cx);
        self.save(cx);
        self.changed(cx);
    }

    /// Adds an empty thread; its conversation starts when first used.
    pub(crate) fn add_thread(
        &mut self,
        bot: &str,
        title: &str,
        folder: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<BotThread, String> {
        let thread = self.roster.create_thread(bot, title, folder)?;
        self.save(cx);
        Ok(thread)
    }

    /// Creates a thread from the UI and shows it.
    pub(crate) fn new_thread(
        &mut self,
        bot: &str,
        folder: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.add_thread(bot, "", folder, cx) {
            Ok(thread) => self.select_thread(bot, &thread.id, window, cx),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    pub(crate) fn retitle_thread(
        &mut self,
        bot: &str,
        target: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) -> Result<BotThread, String> {
        let thread = self
            .roster
            .get_mut(bot)
            .ok_or("Bot not found")?
            .rename_thread(target, title)?;
        self.retitle_session(bot, &thread.id, cx);
        self.save(cx);
        Ok(thread)
    }

    /// Keeps the session behind a thread named after it.
    fn retitle_session(&mut self, bot: &str, thread: &str, cx: &mut Context<Self>) {
        let Some(bot_record) = self.roster.get(bot) else {
            return;
        };
        let Some(session) = bot_record.thread_session(thread) else {
            return;
        };
        let title = session_title(bot_record, thread);
        if let Some(chat) = self.chats.get(&chat_key(bot, thread)) {
            let title = title.clone();
            chat.update(cx, |chat, _| chat.summary.title = title);
        }
        let store = self.store.clone();
        cx.background_executor()
            .spawn(async move {
                let remote = locked(&store)
                    .and_then(|db| db.remote_session(session))
                    .ok()
                    .flatten();
                if let Some(remote) = remote {
                    let _ = remote.tell("sessions.update", json!({"title":title}));
                } else if let Ok(db) = locked(&store) {
                    let _ = db.title(session, &title);
                }
            })
            .detach();
    }

    /// Archives a thread (stopping its open turn) or restores it. History is
    /// always kept.
    pub(crate) fn archive_thread(
        &mut self,
        bot: &str,
        target: &str,
        archived: bool,
        cx: &mut Context<Self>,
    ) -> Result<BotThread, String> {
        let bot_record = self.roster.get(bot).ok_or("Bot not found")?;
        let id = bot_record.find_thread(target)?.id.clone();
        let was_selected = bot_record.selected_thread() == id;
        let key = chat_key(bot, &id);
        if archived && id != MAIN_THREAD {
            self.fail_delegations_of(&key, "The thread was archived before replying.", cx);
        }
        let thread = self
            .roster
            .get_mut(bot)
            .ok_or("Bot not found")?
            .set_thread_archived(&id, archived)?;
        if archived {
            self.drop_chat(&key, cx);
        }
        self.save(cx);
        if archived {
            // Work moved to the main thread needs its chat to be delivered.
            let main_has_work = self.roster.get(bot).is_some_and(|bot| {
                !bot.pending_reports.is_empty()
                    || bot
                        .outbox
                        .iter()
                        .any(|m| bot.message_thread(m) == MAIN_THREAD)
            });
            if main_has_work || (was_selected && self.active.as_deref() == Some(bot)) {
                let selected = self.selected_key(bot);
                self.ensure_chat(&selected, cx);
                self.dispatch(&selected, cx);
                self.ensure_chat(bot, cx);
                self.dispatch(bot, cx);
            }
        }
        self.changed(cx);
        Ok(thread)
    }

    pub(crate) fn file_thread(
        &mut self,
        bot: &str,
        target: &str,
        folder: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Result<BotThread, String> {
        let thread = self.roster.move_thread(bot, target, folder)?;
        self.save(cx);
        Ok(thread)
    }
}
