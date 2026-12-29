//! The dock: the Bots you keep at hand and the threads at work, on the right
//! side of the screen, above every window.
//!
//! It is its own always-on-top window, not an overlay inside the workspace, so
//! it stays while Native Code is hidden or another app has focus. Each seat
//! opens its conversation beside the dock; finished work slides out on a
//! shelf; and an idle dock tucks itself away behind a thin strip.
use super::*;
use gpui::{WeakEntity, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions};

mod chat;
mod menu;
mod motion;
mod paint;
mod seats;
mod shape;
#[cfg(test)]
mod tests;
mod tokens;
mod view;
mod window;

pub(crate) use seats::SeatId;
use seats::{Face, Mood, Seat};
pub(crate) use view::DockView;

/// One Bot's line for the dock and the tray: who it is and what it is doing.
#[derive(Clone)]
pub(crate) struct DockBot {
    pub(crate) id: String,
    pub(super) label: String,
    mascot: String,
    color: u32,
    /// The chat's `bot_state`, upgraded to `working` when a session it started
    /// is still busy.
    pub(crate) state: &'static str,
    /// Finished answers the user has not opened yet.
    unread: usize,
}

/// Whether a Bot state means "doing something you should see".
pub(super) fn bot_busy(state: &str) -> bool {
    matches!(state, "working" | "waiting" | "blocked" | "thinking")
}

/// The word for a Bot state.
pub(crate) fn bot_word(state: &str) -> &'static str {
    match state {
        "thinking" => "Thinking",
        "working" => "Working",
        "waiting" => "Needs you",
        "blocked" => "Blocked",
        "done" => "Done",
        _ => "Idle",
    }
}

/// What the dock reads from the Shell. A plain copy, refreshed outside a draw:
/// reading the chats while drawing would redraw the dock on every token.
#[derive(Clone, Default)]
struct Snapshot {
    seats: Vec<Seat>,
    /// Bots that are not in the dock, for its add menu.
    away: Vec<DockBot>,
    needs_you: usize,
    autohide: bool,
    offset: f32,
}

impl Shell {
    /// Screenshots' fixture: threads and Bots in every state the dock shows,
    /// without a live provider. One turn ends after a while.
    #[cfg(debug_assertions)]
    pub(crate) fn seed_dock_fixture(&mut self, cx: &mut Context<Self>) {
        let threads: Vec<_> = self
            .order
            .iter()
            .copied()
            .filter(|id| {
                self.session_summaries
                    .get(id)
                    .is_some_and(|session| session.title.starts_with("Dock "))
            })
            .collect();
        for (index, id) in threads.into_iter().enumerate() {
            let Some(view) = self.ensure_session(id, cx) else {
                continue;
            };
            view.update(cx, |view, cx| {
                view.busy = true;
                if index == 0 {
                    view.fixture_approval();
                }
                cx.emit(crate::conversation::SessionChanged);
                cx.notify();
            });
            if index == 1 {
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(14))
                        .await;
                    view.update(cx, |view, cx| {
                        view.busy = false;
                        cx.emit(crate::conversation::SessionChanged);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        if let Some(bots) = self.bots.clone() {
            bots.update(cx, |bots, cx| bots.seed_fixture(cx));
        }
        self.workspace.preferences.top_dock_autohide = false;
        cx.notify();
    }

    /// The dock's window, opened while the preference is on and removed when it
    /// turns off. It never takes focus when it opens.
    pub(super) fn sync_dock(&mut self, window: &Window, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let threads = self.live_agents(cx);
        let bots = if self.workspace.preferences.bots {
            self.dock_bots(cx)
        } else {
            Vec::new()
        };
        self.publish_tray(&threads, &bots, window, cx);
        if !self.workspace.preferences.top_dock || !crate::platform::dock() {
            if let Some(handle) = self.dock_window.take() {
                let app: &mut App = cx;
                app.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
            }
            return;
        }
        if let Some(handle) = self.dock_window {
            if handle
                .update(cx, |_, window, _| window.is_visible())
                .is_ok()
            {
                return;
            }
            self.dock_window = None;
        }
        if self.dock_opening {
            return;
        }
        self.dock_opening = true;
        let display = cx.primary_display();
        let size = gpui::size(px(window::WIDTH), px(window::HEIGHT));
        let offset = self.workspace.preferences.dock_offset;
        let bounds = match display.as_ref().map(|display| display.visible_bounds()) {
            Some(area) => Bounds {
                origin: gpui::point(
                    area.right() - size.width,
                    window::vertical(area.top(), area.size.height, size.height, offset),
                ),
                size,
            },
            None => Bounds::centered(None, size, cx),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_movable: false,
            display_id: display.map(|display| display.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("ai.esagra.nativecode.dock".into()),
            ..Default::default()
        };
        let owner = cx.entity().downgrade();
        let app: &mut App = cx;
        app.defer(move |cx| {
            let owner_for_view = owner.clone();
            let result = cx.open_window(options, |window, cx| {
                // Before its first frame, so a click on the dock cannot take
                // focus from the app in use.
                crate::window_style::non_activating_popup(window);
                #[cfg(target_os = "macos")]
                crate::platform::macos::no_shadow(window);
                cx.new(|cx| DockView::new(owner_for_view, window, cx))
            });
            let _ = owner.update(cx, |shell, cx| {
                shell.dock_opening = false;
                shell.dock_window = result.ok();
                cx.notify();
            });
        });
    }

    /// Re-applies the dock window lifecycle after a preference change. Runs on
    /// the main window so it has the `Window` `sync_dock` needs.
    pub(super) fn sync_dock_deferred(&mut self, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let Some(handle) = self.window_handle else {
            return;
        };
        let entity = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                entity.update(cx, |shell, cx| shell.sync_dock(window, cx));
            });
        });
    }

    /// Brings the main window forward and runs something that needs it.
    fn dock_reveal(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(handle) = self.window_handle else {
            return;
        };
        let entity = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                crate::tray::show(window);
                entity.update(cx, |shell, cx| {
                    shell.window_visible = true;
                    act(shell, window, cx);
                    shell.invalidate_chrome(cx);
                    cx.notify();
                });
            });
        });
    }

    /// Brings the main window forward and opens a thread.
    pub(super) fn dock_open_thread(&mut self, id: i64, cx: &mut Context<Self>) {
        self.dock_reveal(cx, move |shell, window, cx| {
            shell.selected_sessions.clear();
            shell.selection_anchor = Some(id);
            shell.open(id, window, cx);
        });
    }

    /// Brings the main window forward and opens a Bot's conversation.
    pub(super) fn dock_land_bot(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = id.to_owned();
        self.dock_reveal(cx, move |shell, window, cx| {
            if let Some(bots) = shell.bots.clone() {
                bots.update(cx, |bots, cx| bots.open(&id, window, cx));
            }
        });
    }

    fn dock_open_settings(&mut self, cx: &mut Context<Self>) {
        self.dock_reveal(cx, |shell, window, cx| {
            let section = crate::settings::Section::General;
            shell.open_settings(section, window, cx);
            if let Some(settings) = &shell.settings {
                settings.update(cx, |settings, cx| settings.reveal(section, "top-dock", cx));
            }
        });
    }

    /// Opens a seat's conversation in the main window.
    fn dock_open_seat(&mut self, id: &SeatId, cx: &mut Context<Self>) {
        match id {
            SeatId::Bot(id) => self.dock_land_bot(id, cx),
            SeatId::Thread(id) => self.dock_open_thread(*id, cx),
        }
    }

    /// Opens a seat's conversation in a window of its own.
    fn dock_open_window(&mut self, id: &SeatId, cx: &mut Context<Self>) {
        match id {
            SeatId::Bot(id) => {
                if let Some(bots) = self.bots.clone() {
                    bots.update(cx, |bots, cx| bots.open_floating(id.clone(), true, cx));
                }
            }
            SeatId::Thread(id) => self.dock_open_thread_popup(*id, cx),
        }
    }

    /// Ends a seat's running turn.
    fn dock_stop(&mut self, id: &SeatId, cx: &mut Context<Self>) {
        match id {
            SeatId::Bot(id) => {
                if let Some(bots) = self.bots.clone() {
                    bots.update(cx, |bots, cx| bots.stop_bot(id, cx));
                }
            }
            SeatId::Thread(id) => {
                if let Some(view) = self.sessions.get(id).cloned() {
                    view.update(cx, |view, cx| view.stop_if_busy(cx));
                }
            }
        }
        cx.notify();
    }

    /// Sends a message from the dock's composer. The answer arrives in the
    /// dock too, so the app in use stays where it was.
    pub(crate) fn dock_send(
        &mut self,
        id: &SeatId,
        text: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match id {
            SeatId::Bot(id) => {
                let bots = self.bots.clone().ok_or("No Bot to message yet")?;
                bots.update(cx, |bots, cx| bots.dock_send(id, text, cx))
            }
            SeatId::Thread(id) => {
                if let Some(block) = self.global_budget_block(cx) {
                    return Err(block);
                }
                let view = self
                    .ensure_session(*id, cx)
                    .ok_or("That thread is no longer available.")?;
                let message = format!("dock-{id}-{}", native_code_core::time::now_ms());
                view.update(cx, |view, cx| {
                    view.deliver_external_message(
                        message,
                        text,
                        native_code_core::delivery::SendMode::Auto,
                        cx,
                    )
                })
                .map(|_| ())
            }
        }
    }

    /// The conversation a seat shows, loading it when it is not open yet.
    fn dock_chat(&mut self, id: &SeatId, cx: &mut Context<Self>) -> Option<Entity<Conversation>> {
        match id {
            SeatId::Bot(id) => self
                .bots
                .clone()?
                .update(cx, |bots, cx| bots.pane_chat(id, cx)),
            SeatId::Thread(id) => {
                let view = self.ensure_session(*id, cx)?;
                view.update(cx, |view, cx| view.load(cx));
                Some(view)
            }
        }
    }

    /// The user has read a seat's conversation in the dock.
    fn dock_seen(&mut self, id: &SeatId, cx: &mut Context<Self>) {
        match id {
            SeatId::Bot(id) => {
                if let Some(bots) = self.bots.clone() {
                    bots.update(cx, |bots, cx| bots.mark_seen(id, cx));
                }
            }
            SeatId::Thread(id) => {
                if self.unseen_finished.remove(id) {
                    self.refresh_session_mark(*id, cx);
                    cx.notify();
                }
            }
        }
    }

    /// Keeps the Bots in the dock in this order, and remembers it.
    fn dock_keep(&mut self, bots: Vec<String>, cx: &mut Context<Self>) {
        if self.workspace.preferences.dock_bots.as_ref() != Some(&bots) {
            self.workspace.preferences.dock_bots = Some(bots);
            self.persist(cx);
            cx.notify();
        }
    }

    fn dock_move(&mut self, offset: f32, cx: &mut Context<Self>) {
        self.workspace.preferences.dock_offset = offset;
        self.persist(cx);
    }

    fn dock_hide(&mut self, cx: &mut Context<Self>) {
        self.workspace.preferences.top_dock = false;
        self.persist(cx);
        self.settings_stale = true;
        self.sync_dock_deferred(cx);
        cx.notify();
    }

    /// The start of a seat's last answer, for the shelf.
    fn dock_preview(&self, id: &SeatId, cx: &App) -> Option<String> {
        let chat = match id {
            SeatId::Bot(id) => self.bots.as_ref()?.read(cx).selected_chat(id)?,
            SeatId::Thread(id) => self.sessions.get(id)?.clone(),
        };
        let rows = chat.read(cx).bot_rows(cx);
        let answer = rows
            .iter()
            .rev()
            .find(|row| row.role == "assistant" && row.first && !row.text.trim().is_empty())?;
        let line = answer.text.lines().find(|line| !line.trim().is_empty())?;
        let line = line.trim_start_matches(['#', '-', '*', '>', ' ']);
        Some(line.replace(['*', '`'], "").chars().take(120).collect())
    }

    /// Asks the screen on behalf of a seat; the answer comes back to it.
    fn dock_ask_screen(&mut self, id: SeatId, cx: &mut Context<Self>) {
        self.ask.seat = Some(id);
        self.trigger_ask_screen(cx);
        if !self.ask.opening {
            self.ask.seat = None;
        }
    }

    /// Opens a seat's chat in the dock.
    pub(super) fn dock_show(&mut self, id: SeatId, cx: &mut Context<Self>) {
        let Some(handle) = self.dock_window else {
            return;
        };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |dock, window, cx| dock.open_chat(id, window, cx));
        });
    }

    /// The requests a conversation waits on, as the dock's chat shows them.
    fn dock_requests(&self, session: i64) -> Vec<native_code_core::needs_you::Item> {
        self.needs_you
            .board
            .items()
            .iter()
            .filter(|item| item.origin.session == session)
            .cloned()
            .collect()
    }

    /// The Bots with their own chat's state, upgraded when a session the Bot
    /// started is still running, as its dashboard does.
    pub(crate) fn dock_bots(&self, cx: &App) -> Vec<DockBot> {
        let Some(bots) = &self.bots else {
            return Vec::new();
        };
        let bots = bots.read(cx);
        // Launch bookkeeping walks every session; skip it for Bots that never
        // started one.
        let views = if bots.roster.bots.iter().any(|bot| !bot.launches.is_empty()) {
            self.bot_session_views(cx)
        } else {
            Vec::new()
        };
        bots.roster
            .bots
            .iter()
            .filter(|bot| !bot.archived)
            .map(|bot| {
                // While a chat is still loading, a queued message already
                // means the Bot is working; a failed one does not.
                let state = if bots.bot_loaded(&bot.id) {
                    bots.bot_state_of(&bot.id, cx)
                } else if bot.outbox.iter().any(|message| message.error.is_none()) {
                    "working"
                } else {
                    "idle"
                };
                let busy = views
                    .iter()
                    .any(|view| view.busy && bot.launches.iter().any(|l| l.session_id == view.id));
                let state = match state {
                    "idle" if busy => "working",
                    state => state,
                };
                let unread = bots.bot_unread(bot, cx);
                DockBot {
                    id: bot.id.clone(),
                    label: bot.label(),
                    mascot: bot.mascot.clone(),
                    color: bot.color,
                    state,
                    unread,
                }
            })
            .collect()
    }

    /// What the dock shows now. `open` is the seat whose chat is open there: a
    /// thread keeps its place until its chat closes.
    fn dock_snapshot(&self, open: Option<&SeatId>, cx: &App) -> Snapshot {
        let preferences = &self.workspace.preferences;
        let mut bots = if preferences.bots {
            self.dock_bots(cx)
        } else {
            Vec::new()
        };
        let mut seats = Vec::new();
        match &preferences.dock_bots {
            None => seats.extend(bots.drain(..).map(|bot| Seat::bot(bot, true))),
            Some(kept) => {
                for id in kept {
                    if let Some(at) = bots.iter().position(|bot| bot.id == *id) {
                        seats.push(Seat::bot(bots.remove(at), true));
                    }
                }
            }
        }
        let away = bots.clone();
        // A Bot out of the dock visits it while it has something to say.
        seats.extend(bots.into_iter().filter_map(|bot| {
            let visiting = bot_busy(bot.state)
                || bot.unread > 0
                || matches!(open, Some(SeatId::Bot(id)) if *id == bot.id);
            visiting.then(|| Seat::bot(bot, false))
        }));
        let threads = self.live_agents(cx);
        let idle = match open {
            Some(SeatId::Thread(id)) if !threads.iter().any(|thread| thread.id == *id) => {
                self.sessions.get(id).map(|view| {
                    let view = view.read(cx);
                    self.dock_thread(*id, view.display_title(), &view.summary.cwd)
                })
            }
            _ => None,
        };
        // In the order they started, so an approval does not reshuffle them.
        let mut working: Vec<_> = threads.iter().collect();
        working.sort_by_key(|thread| (thread.started_at.unwrap_or(u64::MAX), thread.id));
        seats.extend(working.into_iter().map(|thread| Seat {
            mood: if thread.needs_approval {
                Mood::Waiting
            } else if thread.done {
                Mood::Done
            } else {
                Mood::Working
            },
            activity: thread.activity.clone(),
            started_at: thread.started_at.filter(|_| !thread.done),
            took: thread.duration_ms,
            ..self.dock_thread(thread.id, thread.title.clone(), &thread.cwd)
        }));
        seats.extend(idle);
        Snapshot {
            seats,
            away,
            needs_you: self.needs_you_count(),
            autohide: preferences.top_dock_autohide,
            offset: preferences.dock_offset,
        }
    }

    fn dock_thread(&self, id: i64, title: String, cwd: &str) -> Seat {
        Seat {
            id: SeatId::Thread(id),
            name: title,
            place: self.project_label(cwd),
            face: Face::Project {
                path: cwd.to_owned(),
                appearance: Box::new(self.appearance(cwd)),
            },
            fixed: false,
            mood: Mood::Idle,
            activity: String::new(),
            started_at: None,
            took: None,
        }
    }
}
