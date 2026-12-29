//! The shell's half of the notification-area icon.
//!
//! The icon lives in `crate::tray`: it owns the platform's icon, its menu and
//! the hide/restore of the workspace window. Here the shell publishes what that
//! menu should say and performs the command a click sends back, always on the
//! main thread and always outside the window procedure.
use super::*;
#[cfg(any(windows, target_os = "linux"))]
use crate::tray::{self, Command};

impl Shell {
    /// Creates the icon when "Close to tray" is on, and removes it when the
    /// preference turns off. Idempotent: the settings pages call it on every
    /// change.
    pub(super) fn init_tray(&mut self, cx: &mut Context<Self>) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            if cx.is_test() {
                return;
            }
            let wanted = self.workspace.preferences.close_to_tray;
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
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = cx;
        }
    }

    /// Publishes the working threads and Bots the tray menu lists.
    pub(super) fn publish_tray(
        &mut self,
        threads: &[super::live_agents::LiveAgent],
        bots: &[super::dock::DockBot],
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(any(windows, target_os = "linux"))]
        {
            let _ = cx;
            if self.tray_commands.is_none() {
                return;
            }
            self.window_visible = tray::visible(window);
            tray::update(tray::Model {
                shown: self.window_visible,
                threads: threads
                    .iter()
                    .filter(|thread| !thread.done)
                    .map(|thread| (thread.id, thread.title.clone()))
                    .collect(),
                bots: bots
                    .iter()
                    .filter(|bot| super::dock::bot_busy(bot.state))
                    .map(|bot| (bot.id.clone(), bot.label.clone()))
                    .collect(),
            });
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            // No notification area: the window is the app while it is up.
            let _ = (threads, bots, window, cx);
            self.window_visible = true;
        }
    }

    /// One click in the notification area: show, hide, quit or open work.
    #[cfg(any(windows, target_os = "linux"))]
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
            Command::Session(id) => self.tray_open(cx, move |shell, window, cx| {
                shell.selected_sessions.clear();
                shell.selection_anchor = Some(id);
                shell.open(id, window, cx);
                shell.invalidate_chrome(cx);
            }),
            Command::Bot(id) => self.tray_open(cx, move |shell, window, cx| {
                if let Some(bots) = shell.bots.clone() {
                    bots.update(cx, |bots, cx| bots.open(&id, window, cx));
                }
            }),
        }
    }

    /// Focuses the window, then runs something that needs it, once the effect
    /// cycle has released the entities on the stack.
    #[cfg(any(windows, target_os = "linux"))]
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
    #[cfg(any(windows, target_os = "linux"))]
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
    #[cfg(all(any(windows, target_os = "linux"), not(test)))]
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
