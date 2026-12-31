//! The shell's half of the notification-area icon.
//!
//! The icon lives in `crate::tray`: it owns the platform's icon, its menu and
//! the hide/restore of the workspace window. Here the shell publishes what that
//! menu should say and performs the command a click sends back, always on the
//! main thread and always outside the window procedure.
use super::*;
use crate::tray::{self, Command};

impl Shell {
    /// Creates the icon when "Close to tray" is on, and removes it when the
    /// preference turns off. Idempotent: the settings pages call it on every
    /// change.
    pub(super) fn init_tray(&mut self, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let wanted = crate::platform::tray(&self.workspace.preferences);
        if wanted && self.tray_commands.is_some() {
            return;
        }
        self.tray_commands = None;
        tray::remove();
        if !wanted {
            return;
        }
        let Some(commands) = tray::start() else {
            self.error = Some("The notification-area icon could not be created".into());
            return;
        };
        self.tray_commands = Some(cx.spawn(async move |this, cx| {
            while let Ok(command) = commands.recv().await {
                if this
                    .update(cx, |this, cx| this.tray_command(command, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// Publishes the working threads and Bots the tray menu lists.
    pub(super) fn publish_tray(
        &mut self,
        threads: &[super::live_agents::LiveAgent],
        bots: &[super::dock::DockBot],
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.window_visible = tray::visible(window);
        if self.tray_commands.is_none() {
            return;
        }
        #[cfg(not(target_os = "macos"))]
        let bots = {
            let _ = cx;
            bots.iter()
                .filter(|bot| super::dock::bot_busy(bot.state))
                .map(|bot| (bot.id.clone(), bot.label.clone()))
                .collect()
        };
        // The menu bar opens any Bot's chat, busy or not.
        #[cfg(target_os = "macos")]
        let bots = {
            let _ = bots;
            self.bots.as_ref().map_or_else(Vec::new, |bots| {
                let roster = &bots.read(cx).roster;
                let listed = roster.bots.iter().filter(|bot| !bot.archived);
                listed.map(|bot| (bot.id.clone(), bot.label())).collect()
            })
        };
        tray::update(tray::Model {
            shown: self.window_visible,
            threads: threads
                .iter()
                .filter(|thread| !thread.done)
                .map(|thread| (thread.id, thread.title.clone()))
                .collect(),
            bots,
        });
    }

    /// One click in the notification area: show, hide, quit or open work.
    fn tray_command(&mut self, command: Command, cx: &mut Context<Self>) {
        match command {
            Command::Show => {
                if let Some(handle) = self.window_handle {
                    let _ = handle.update(cx, |_, window, _| tray::show(window));
                }
                self.window_visible = true;
                tray::set_shown(true);
                cx.notify();
            }
            Command::Hide => {
                if !self.tray_hinted {
                    self.tray_hinted = true;
                    tray::balloon(
                        "Native Code is still running",
                        "Threads and Bots keep working here. Reopen it from this icon, or quit from its menu.",
                    );
                }
                if let Some(handle) = self.window_handle {
                    let _ = handle.update(cx, |_, window, _| tray::hide(window));
                }
                self.window_visible = false;
                tray::set_shown(false);
            }
            Command::Quit => self.quit_from_tray(cx),
            // Both are panels of their own: the workspace stays as it is.
            #[cfg(target_os = "macos")]
            Command::Composer => {
                if let Some(handle) = self.window_handle {
                    let entity = cx.entity();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            entity.update(cx, |shell, cx| shell.show_quick_composer(window, cx));
                        });
                    });
                }
            }
            #[cfg(target_os = "macos")]
            Command::Bot(id) => {
                if let Some(bots) = self.bots.clone() {
                    bots.update(cx, |bots, cx| bots.open_floating(id, true, cx));
                }
            }
            Command::Session(id) => self.tray_open(cx, move |shell, window, cx| {
                shell.selected_sessions.clear();
                shell.selection_anchor = Some(id);
                shell.open(id, window, cx);
                shell.invalidate_chrome(cx);
            }),
            #[cfg(not(target_os = "macos"))]
            Command::Bot(id) => self.tray_open(cx, move |shell, window, cx| {
                if let Some(bots) = shell.bots.clone() {
                    bots.update(cx, |bots, cx| bots.open(&id, window, cx));
                }
            }),
        }
    }

    /// Focuses the window, then runs something that needs it, once the effect
    /// cycle has released the entities on the stack.
    fn tray_open(
        &mut self,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if let Some(handle) = self.window_handle {
            let entity = cx.entity();
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    tray::show(window);
                    entity.update(cx, |shell, cx| {
                        shell.window_visible = true;
                        act(shell, window, cx);
                        shell.invalidate_chrome(cx);
                        cx.notify();
                    });
                });
            });
        }
    }

    /// "Quit Native Code" from the tray menu: it asks about unsaved files the
    /// same way closing the window does.
    fn quit_from_tray(&mut self, cx: &mut Context<Self>) {
        let Some(handle) = self.window_handle else {
            crate::quit(cx);
            return;
        };
        let entity = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                tray::show(window);
                entity.update(cx, |shell, cx| {
                    shell.window_visible = true;
                    shell.request_quit(window, cx);
                });
            });
        });
    }

    /// Closing the window with "Close to tray" on: the threads, terminals and
    /// child processes keep running behind the notification-area icon.
    #[cfg(not(test))]
    pub(super) fn hide_to_tray(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if !self.workspace.preferences.close_to_tray || !tray::available() || self.unsaved_files(cx)
        {
            return false;
        }
        if !self.tray_hinted {
            self.tray_hinted = true;
            tray::balloon(
                "Native Code is still running",
                "Threads and Bots keep working here. Reopen it from this icon, or quit from its menu.",
            );
        }
        tray::hide(window);
        self.window_visible = false;
        tray::set_shown(false);
        true
    }
}

/// Brings the workspace window forward when a later launch asks for the
/// running instance: restores it from hidden/minimized and activates the app.
pub(crate) fn focus_existing(cx: &mut App) {
    let shell = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<Shell>());
    if let Some(shell) = shell {
        let _ = shell.update(cx, |shell, window, cx| {
            crate::tray::show(window);
            shell.window_visible = true;
            crate::tray::set_shown(true);
            cx.notify();
        });
    }
    cx.activate(true);
}

/// A click on the app's icon in the macOS Dock: a hidden window comes back.
#[cfg(target_os = "macos")]
pub(crate) fn reopen(cx: &mut App) {
    let shell = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<Shell>());
    if let Some(shell) = shell {
        let _ = shell.update(cx, |shell, window, cx| {
            if !tray::visible(window) {
                tray::show(window);
                shell.window_visible = true;
                cx.notify();
            }
        });
    }
}
