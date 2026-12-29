use super::*;

impl Shell {
    /// Registers (or re-registers) the system-wide Ask the screen shortcut.
    /// Any registration error is non-blocking: it appears as a toast and in
    /// Settings → General with Retry and a shortcut link.
    pub(super) fn configure_ask_screen(&mut self, cx: &mut Context<Self>) {
        let allow_register = !cx.is_test();
        let before = self.ask.error.clone();
        let receiver = self
            .ask
            .configure(&self.workspace.preferences, allow_register);
        if let Some(receiver) = receiver {
            self.ask.task = Some(cx.spawn(async move |this, cx| {
                while receiver.recv().await.is_ok() {
                    let _ = this.update(cx, |this, cx| this.trigger_ask_screen(cx));
                }
            }));
        }
        let after = self.ask.error.clone();
        if before != after {
            if let Some(error) = after {
                log::error!("Ask the screen shortcut unavailable: {error}");
                self.ask.announced_error = Some(error.clone());
                self.error = Some(error);
            } else if let Some(announced) = self.ask.announced_error.take()
                && self.error.as_deref() == Some(announced.as_str())
            {
                self.error = None;
            }
            self.sync_settings(cx);
            cx.notify();
        }
    }

    pub(super) fn retry_ask_screen_hotkey(&mut self, cx: &mut Context<Self>) {
        self.ask.retry();
        self.configure_ask_screen(cx);
    }

    /// Hotkey callback: freeze the desktop off the UI thread, then open one
    /// overlay window per monitor. Re-entrant while opening or open is ignored.
    pub(super) fn trigger_ask_screen(&mut self, cx: &mut Context<Self>) {
        if self.ask.opening || self.ask.is_open() || !self.workspace.preferences.ask_screen {
            return;
        }
        if !crate::platform::reads_screen() {
            self.ask.seat = None;
            self.error = Some(crate::platform::SCREEN_DENIED.into());
            crate::platform::ask_to_read_screen(cx);
            cx.notify();
            return;
        }
        self.ask.opening = true;
        self.ask.previous_foreground = crate::ask_screen::previous_foreground();
        let work = cx
            .background_executor()
            .spawn(async move { crate::ask_screen::capture_desktop() });
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.ask.opening = false;
                match result {
                    Ok(desktop) => this.show_ask_screen(desktop, cx),
                    Err(error) => {
                        log::error!("Ask the screen capture failed: {error}");
                        this.ask.previous_foreground = None;
                        this.ask.seat = None;
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        });
        self.ask.capture = Some(task);
    }

    fn show_ask_screen(
        &mut self,
        desktop: crate::ask_screen::FrozenDesktop,
        cx: &mut Context<Self>,
    ) {
        let chooser = self.ask_screen_chooser(cx);
        if chooser.targets.is_empty() {
            self.ask.seat = None;
            self.ask.previous_foreground = None;
            self.error = Some("Open a thread or create a Bot before using Ask the screen.".into());
            cx.notify();
            return;
        }
        let displays = cx.displays();
        let desktop = std::sync::Arc::new(desktop);
        let (monitors, control) = crate::ask_screen::overlay_monitors(&desktop, &displays);
        if monitors.is_empty() {
            self.ask.seat = None;
            self.ask.previous_foreground = None;
            self.error = Some("No display is available to show the screen capture.".into());
            cx.notify();
            return;
        }
        let staging_dir = crate::ask_screen::prepare_staging();
        self.ask.staging_dir = Some(staging_dir.clone());
        let screen = cx.new(|cx| {
            crate::ask_screen::AskScreen::new(desktop, monitors, control, chooser, staging_dir, cx)
        });
        self.ask.screen = Some(screen.clone());
        self.ask.events = Some(cx.subscribe(
            &screen,
            |this, _, event: &crate::ask_screen::Event, cx| match event {
                crate::ask_screen::Event::Cancel => this.cancel_ask_screen(cx),
                crate::ask_screen::Event::Confirm(submission) => {
                    this.submit_ask_screen(submission.clone(), cx)
                }
            },
        ));
        match crate::ask_screen::open_overlay_windows(screen, control, cx) {
            Ok(windows) => {
                self.ask.windows = windows;
                cx.notify();
            }
            Err(error) => {
                log::error!("Ask the screen overlay failed: {error}");
                self.ask.screen = None;
                self.ask.seat = None;
                self.ask.events = None;
                self.ask.previous_foreground = None;
                if let Some(dir) = self.ask.staging_dir.take() {
                    crate::ask_screen::cleanup_staging_dir(&dir);
                }
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    /// Builds the quick chooser from the current thread/Bot state. Bot chats,
    /// Bot-owned sessions, hidden sessions, archived items and remote threads
    /// can never become targets.
    fn ask_screen_chooser(&self, cx: &App) -> crate::ask_screen::Chooser {
        let bots_manager = self.bots.as_ref().map(|bots| bots.read(cx));
        // Asked from a dock seat, that seat is the target.
        let (seat_thread, seat_bot) = match &self.ask.seat {
            Some(dock::SeatId::Thread(id)) => (Some(*id), None),
            Some(dock::SeatId::Bot(id)) => (None, Some(id.clone())),
            None => (None, None),
        };
        let active_bot = seat_bot.or_else(|| {
            bots_manager
                .as_ref()
                .filter(|_| seat_thread.is_none())
                .and_then(|bots| bots.active.clone())
        });
        let mut bot_chats = std::collections::HashSet::new();
        let mut bot_owned = std::collections::HashSet::new();
        let mut hidden_sessions = std::collections::HashSet::new();
        let mut bots = Vec::new();
        if let Some(bots_manager) = &bots_manager {
            hidden_sessions.extend(bots_manager.roster.hidden_sessions.iter().copied());
            for bot in &bots_manager.roster.bots {
                bot_chats.extend(bot.thread_sessions());
                bot_owned.extend(bot.launches.iter().map(|launch| launch.session_id));
                bot_owned.extend(bot.habit_sessions.iter().copied());
                bots.push(crate::ask_screen::BotCandidate {
                    id: bot.id.clone(),
                    name: bot.label(),
                    archived: bot.archived,
                });
            }
        }
        let threads = self
            .session_summaries
            .values()
            .map(|session| crate::ask_screen::ThreadCandidate {
                id: session.id,
                title: session.title.clone(),
                cwd: session.cwd.clone(),
                updated_at: session.updated_at,
                archived: session.archived,
                hidden: bot_chats.contains(&session.id)
                    || bot_owned.contains(&session.id)
                    || hidden_sessions.contains(&session.id),
                remote: session.cwd.starts_with("remote://"),
            })
            .collect();
        // A visible Bot chat is the current surface; otherwise the active
        // thread (or the most recent one) is the default target.
        let active_thread = if active_bot.is_some() {
            None
        } else {
            seat_thread.or(self.workspace.active).filter(|id| {
                !bot_chats.contains(id) && !bot_owned.contains(id) && !hidden_sessions.contains(id)
            })
        };
        crate::ask_screen::build_chooser(active_thread, active_bot.as_deref(), threads, bots)
    }

    fn submit_ask_screen(
        &mut self,
        submission: crate::ask_screen::Submission,
        cx: &mut Context<Self>,
    ) {
        let result = match &submission.target {
            crate::ask_screen::AskTarget::Thread { id, .. } => {
                self.send_ask_screen_thread(*id, &submission, cx)
            }
            crate::ask_screen::AskTarget::Bot { id, .. } => {
                self.send_ask_screen_bot(id, &submission, cx)
            }
        };
        match result {
            Ok(()) => self.close_ask_screen(false, cx),
            Err(error) => {
                let screen = self.ask.screen.clone();
                cx.defer(move |cx| {
                    if let Some(screen) = screen {
                        screen.update(cx, |screen, cx| screen.set_error(error, cx));
                    }
                });
            }
        }
    }

    fn send_ask_screen_thread(
        &mut self,
        id: i64,
        submission: &crate::ask_screen::Submission,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.session_summaries.contains_key(&id) {
            return Err("That thread is no longer available. Choose another target.".into());
        }
        let Some(view) = self.ensure_session(id, cx) else {
            return Err("That thread is no longer available. Choose another target.".into());
        };
        if self.session_metadata(id, cx).has_saved_draft() {
            return Err(
                "That thread has an unsent draft. Clear it or choose another target.".into(),
            );
        }
        let adopted = locked(&self.store)?
            .adopt_attachments(
                id,
                &submission.staging_dir,
                vec![submission.image.clone()],
                std::slice::from_ref(&submission.image),
            )?
            .into_iter()
            .next()
            .unwrap_or_else(|| submission.image.clone());
        let prompt = submission.note.clone();
        match view.update(cx, |view, cx| {
            view.ask_screen_submit(prompt, adopted.clone(), cx)
        }) {
            Ok(()) => {
                self.land_ask_screen(dock::SeatId::Thread(id), cx);
                Ok(())
            }
            Err(error) => {
                let _ = std::fs::remove_file(&adopted);
                Err(error)
            }
        }
    }

    fn send_ask_screen_bot(
        &mut self,
        id: &str,
        submission: &crate::ask_screen::Submission,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(bots) = self.bots.clone() else {
            return Err("Bots are unavailable in this window.".into());
        };
        let result = bots.update(cx, |bots, cx| {
            bots.ask_screen_send(
                id,
                submission.note.clone(),
                submission.image.clone(),
                &submission.staging_dir,
                cx,
            )
        });
        if result.is_ok() {
            self.land_ask_screen(dock::SeatId::Bot(id.to_owned()), cx);
        }
        result
    }

    /// Shows where the capture went: the dock when it was asked from there,
    /// else the main window.
    fn land_ask_screen(&mut self, id: dock::SeatId, cx: &mut Context<Self>) {
        if self.ask.seat.take().is_some() {
            self.dock_show(id, cx);
            return;
        }
        match id {
            dock::SeatId::Thread(id) => self.dock_open_thread(id, cx),
            dock::SeatId::Bot(id) => self.dock_land_bot(&id, cx),
        }
    }

    pub(super) fn cancel_ask_screen(&mut self, cx: &mut Context<Self>) {
        if !self.ask.is_open() && self.ask.staging_dir.is_none() {
            return;
        }
        self.close_ask_screen(true, cx);
    }

    fn close_ask_screen(&mut self, restore_focus: bool, cx: &mut Context<Self>) {
        let windows = std::mem::take(&mut self.ask.windows);
        let events = self.ask.events.take();
        let screen = self.ask.screen.take();
        self.ask.seat = None;
        if let Some(dir) = self.ask.staging_dir.take() {
            crate::ask_screen::cleanup_staging_dir(&dir);
        }
        let previous = if restore_focus {
            self.ask.previous_foreground.take()
        } else {
            self.ask.previous_foreground = None;
            None
        };
        cx.defer(move |cx| {
            if let Some(events) = events {
                drop(events);
            }
            for handle in windows {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
            drop(screen);
            if let Some(previous) = previous {
                crate::ask_screen::restore_previous_foreground(previous);
            }
        });
        cx.notify();
    }

    /// An overlay window closed outside our own cleanup (for example Alt+F4):
    /// cancel the whole capture session and restore the previous foreground.
    pub(super) fn ask_screen_window_closed(&mut self, id: gpui::WindowId, cx: &mut Context<Self>) {
        if self
            .ask
            .windows
            .iter()
            .any(|handle| handle.window_id() == id)
        {
            self.cancel_ask_screen(cx);
        }
    }
}
