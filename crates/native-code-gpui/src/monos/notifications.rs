use super::*;
use gpui::SvgRenderer;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};

/// Forward request-level changes even when the attention boolean is unchanged.
pub(crate) struct NotificationChanged;
impl EventEmitter<NotificationChanged> for Monos {}

/// Capture before dispatch starts another queued turn or a finished run is
/// removed. Consumers need no live entity borrow to deliver this completion.
pub(crate) struct NotificationFinished {
    pub summary: Session,
    pub body: String,
    pub habit: bool,
    pub was_cancelled: bool,
}
impl EventEmitter<NotificationFinished> for Monos {}

/// A Mono wrote to its chat on its own, as a habit's or heartbeat's report.
/// Its main chat session and what it said, for paired phones.
pub(crate) struct NotificationPosted {
    pub session: i64,
    pub body: String,
}
impl EventEmitter<NotificationPosted> for Monos {}

impl Monos {
    pub(crate) fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        self.error = None;
        self.failed_reports.clear();
        cx.notify();
    }

    pub(crate) fn all_notification_chats(&self, cx: &App) -> Vec<Entity<Conversation>> {
        let mut seen = HashSet::new();
        self.chats
            .values()
            .chain(self.running.values().map(|run| &run.view))
            .filter(|view| seen.insert(view.read(cx).summary.id))
            .cloned()
            .collect()
    }
    /// The Mono a session belongs to: its own chat or one of its habit runs.
    pub(crate) fn notification_mono(&self, id: i64) -> Option<&Mono> {
        self.roster
            .monos
            .iter()
            .find(|m| m.thread_of_session(id).is_some() || m.habit_sessions.contains(&id))
    }
    /// Who a session's notifications come from, when that is a Bot: its current
    /// name. The session's stored title is what the Bot was called when its
    /// chat was created, or one habit's run, and never names the sender.
    pub(crate) fn notification_sender(&self, id: i64) -> Option<String> {
        self.notification_mono(id).map(Mono::label)
    }
    /// The Bot's avatar as a PNG the operating system can read, rendered once
    /// per look beside the Bot workspaces. `None` leaves the app's own icon.
    pub(crate) fn notification_avatar(&self, id: i64, renderer: &SvgRenderer) -> Option<PathBuf> {
        let mono = self.notification_mono(id)?;
        let mut look = DefaultHasher::new();
        (&mono.mascot, mono.color, env!("NATIVE_CODE_VERSION")).hash(&mut look);
        let directory = self.root.parent()?.join("notification-avatars");
        let path = directory.join(format!("{:016x}.png", look.finish()));
        if !path.is_file() {
            let picture = avatar::still_image(&mono.mascot, mono.color, renderer)?;
            // Written aside so a failed write never leaves a broken picture.
            let partial = path.with_extension("tmp");
            std::fs::create_dir_all(&directory).ok()?;
            picture
                .save_with_format(&partial, image::ImageFormat::Png)
                .ok()?;
            std::fs::rename(&partial, &path).ok()?;
        }
        Some(path)
    }
    #[cfg(all(test, target_os = "windows"))]
    pub(crate) fn rename_for_test(&mut self, id: &str, name: &str) {
        self.roster.get_mut(id).expect("Bot").name = name.into();
    }
    pub(crate) fn active_notification_session(&self, cx: &App) -> Option<i64> {
        if self.settings.is_some() || self.active_room.is_some() {
            return None;
        }
        self.chat().map(|chat| chat.read(cx).summary.id)
    }
    pub(crate) fn notification_entity(&self, id: i64, cx: &App) -> Option<Entity<Conversation>> {
        self.chats
            .values()
            .chain(self.running.values().map(|run| &run.view))
            .find(|view| view.read(cx).summary.id == id)
            .cloned()
    }
    /// Main Mono chats stay in their workspace. A habit run has no dedicated
    /// Mono-chat surface: return false so the host opens that exact session.
    pub(crate) fn open_notification_session(
        &mut self,
        id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.prefs.monos {
            return false;
        }
        let Some((mono, thread)) = self.roster.of_session(id).map(|mono| {
            let thread = mono.thread_of_session(id).map(str::to_owned);
            (mono.id.clone(), thread)
        }) else {
            return false;
        };
        self.settings = None;
        self.route = None;
        if let Some(thread) = thread
            && let Some(found) = self.roster.get_mut(&mono)
        {
            found.select_thread(&thread);
        }
        self.open(&mono, window, cx);
        true
    }
}
