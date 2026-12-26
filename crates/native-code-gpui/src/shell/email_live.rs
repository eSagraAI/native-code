//! Shell side of live email: starts the background workers once at app
//! startup, keeps the navigation unread badge reconciled from service
//! events, and wakes mail sync when the window becomes active again.
use super::*;
use native_code_core::email::{EmailEvent, EventPoll};

impl Shell {
    /// Called once during startup, after the shared Email service exists.
    pub(super) fn init_email_live(&mut self, cx: &mut Context<Self>) {
        let Some(service) = native_code_core::email::global() else {
            return;
        };
        if !cx.is_test() {
            if let Err(error) = service.start_live_sync() {
                log::warn!("Email live sync is unavailable: {error}");
            }
            let quit_service = service.clone();
            cx.on_app_quit(move |_, _| {
                quit_service.stop_live_sync();
                async {}
            })
            .detach();
        }

        let task_service = service.clone();
        let prime_service = service.clone();
        let mut events = service.subscribe_events();
        self.email_live_task = Some(cx.spawn(async move |this, cx| {
            loop {
                match events.recv().await {
                    EventPoll::Event(event) => match event {
                        EmailEvent::Mailbox { total_unread, .. }
                        | EmailEvent::Local { total_unread, .. } => {
                            let _ = this.update(cx, |shell, cx| {
                                shell.set_email_unread(total_unread, cx);
                            });
                        }
                        EmailEvent::Accounts => {
                            let service = task_service.clone();
                            let work = cx
                                .background_executor()
                                .spawn(async move { service.total_unread() });
                            if let Ok(total) = work.await {
                                let _ = this.update(cx, |shell, cx| {
                                    shell.set_email_unread(total, cx);
                                });
                            }
                        }
                        EmailEvent::Status { .. } => {}
                    },
                    EventPoll::Lagged => {
                        let service = task_service.clone();
                        let work = cx
                            .background_executor()
                            .spawn(async move { service.total_unread() });
                        if let Ok(total) = work.await {
                            let _ = this.update(cx, |shell, cx| {
                                shell.set_email_unread(total, cx);
                            });
                        }
                    }
                    EventPoll::Closed => break,
                    EventPoll::Empty => {}
                }
            }
        }));

        // Prime the badge from the SQLite cache without blocking the UI.
        // Tests share one process-wide service (and its reused temp folder),
        // so they start from a known zero badge instead.
        if !cx.is_test() {
            let work = cx
                .background_executor()
                .spawn(async move { prime_service.total_unread() });
            cx.spawn(async move |this, cx| {
                if let Ok(total) = work.await {
                    let _ = this.update(cx, |shell, cx| {
                        shell.set_email_unread(total, cx);
                    });
                }
            })
            .detach();
        }
    }

    /// Sets the unread total painted on the Email navigation icons.
    pub(crate) fn set_email_unread(&mut self, total: i64, cx: &mut Context<Self>) {
        let total = total.max(0);
        if self.email_unread_total == total {
            return;
        }
        self.email_unread_total = total;
        if self.workspace.classic_layout {
            // The classic project rail is a child chrome entity; notify it
            // so its unread badge redraws with the Shell.
            self.projects_frame.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    /// How many unread messages the navigation badge shows.
    pub(crate) fn email_unread_count(&self) -> usize {
        usize::try_from(self.email_unread_total.max(0)).unwrap_or(usize::MAX)
    }
}

#[cfg(test)]
mod tests {
    use crate::shell::tests::window;
    use gpui::{TestAppContext, VisualTestContext, px};

    fn bind(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::shell::bind_keys(cx);
            crate::input::bind(cx);
            crate::popover::bind(cx);
        });
    }

    #[gpui::test]
    fn email_unread_badge_tracks_count_without_moving_the_rail(cx: &mut TestAppContext) {
        bind(cx);
        let (window, _, _) = window(cx);
        cx.run_until_parked();
        cx.refresh().unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        // Shared global test data can carry a cached unread total from an
        // earlier process; start from a known zero badge.
        window
            .update(visual, |shell, _, cx| shell.set_email_unread(0, cx))
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        let email = visual
            .debug_bounds("icon-rail-email")
            .expect("Email icon in the rail");
        let inbox = visual.debug_bounds("icon-rail-inbox").unwrap();
        let todos = visual.debug_bounds("icon-rail-todos").unwrap();
        let initial = window
            .read_with(visual, |shell, _| {
                (shell.email_unread_total, shell.email_unread_count())
            })
            .unwrap();
        let stray = visual.debug_bounds("icon-rail-email-count");
        assert!(
            stray.is_none(),
            "unexpected initial badge: count={initial:?} bounds={stray:?}"
        );

        window
            .update(visual, |shell, _, cx| shell.set_email_unread(7, cx))
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        let badge = visual
            .debug_bounds("icon-rail-email-count")
            .expect("unread badge");
        // The badge is an overlay: the button and its neighbors keep their
        // exact geometry when mail arrives.
        assert_eq!(
            visual.debug_bounds("icon-rail-email").unwrap(),
            email,
            "Email button must not move or resize"
        );
        assert_eq!(visual.debug_bounds("icon-rail-inbox").unwrap(), inbox);
        assert_eq!(visual.debug_bounds("icon-rail-todos").unwrap(), todos);
        assert!(
            badge.left() >= email.left(),
            "badge stays inside the button"
        );
        assert!(badge.right() <= email.right());
        assert!(badge.top() >= email.top());
        assert!(badge.bottom() <= email.bottom());

        // Large counts clamp to 99+ and still fit inside the same button.
        window
            .update(visual, |shell, _, cx| shell.set_email_unread(420, cx))
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert_eq!(visual.debug_bounds("icon-rail-email").unwrap(), email);
        let clamped = visual.debug_bounds("icon-rail-email-count").unwrap();
        assert!(clamped.left() >= email.left());
        assert!(clamped.right() <= email.right());

        window
            .update(visual, |shell, _, cx| shell.set_email_unread(0, cx))
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("icon-rail-email-count").is_none());
        assert_eq!(visual.debug_bounds("icon-rail-email").unwrap(), email);
    }

    #[gpui::test]
    fn classic_navigation_shows_email_unread_count(cx: &mut TestAppContext) {
        bind(cx);
        let (window, _, _) = window(cx);
        cx.run_until_parked();
        cx.refresh().unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        window
            .update(visual, |shell, _, cx| {
                shell.set_email_unread(0, cx);
                shell.workspace.classic_layout = true;
                shell.invalidate_chrome(cx);
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        let row = visual
            .debug_bounds("sidebar-navigation-Email")
            .expect("classic Email navigation row");
        let initial = window
            .read_with(visual, |shell, _| {
                (shell.email_unread_total, shell.email_unread_count())
            })
            .unwrap();
        let stray = visual.debug_bounds("sidebar-navigation-email-count");
        assert!(
            stray.is_none(),
            "unexpected classic badge: count={initial:?} bounds={stray:?}"
        );
        window
            .update(visual, |shell, _, cx| shell.set_email_unread(12, cx))
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        let count = visual
            .debug_bounds("sidebar-navigation-email-count")
            .expect("classic unread count");
        assert_eq!(
            visual.debug_bounds("sidebar-navigation-Email").unwrap(),
            row,
            "count appears inside the fixed row without resizing it"
        );
        assert!(count.left() >= row.left() && count.right() <= row.right());
        assert!(count.top() >= row.top() && count.bottom() <= row.bottom());
        window
            .update(visual, |shell, _, cx| shell.set_email_unread(0, cx))
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(
            visual
                .debug_bounds("sidebar-navigation-email-count")
                .is_none()
        );
    }

    #[gpui::test]
    fn email_view_panes_and_compose_sheet_fit_the_window(cx: &mut TestAppContext) {
        bind(cx);
        let (window, _, _) = window(cx);
        cx.run_until_parked();
        cx.refresh().unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        let entry = visual
            .debug_bounds("icon-rail-email")
            .expect("Email icon in the rail");
        visual.simulate_click(entry.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();

        let view = visual.debug_bounds("email-view").unwrap();
        let sidebar = visual.debug_bounds("email-sidebar").expect("email sidebar");
        let list = visual
            .debug_bounds("email-list-pane")
            .expect("email list pane");
        let reading = visual
            .debug_bounds("email-reading-pane")
            .expect("email reading pane");
        assert_eq!(sidebar.size.width, px(crate::email::SIDEBAR_WIDTH));
        assert_eq!(list.size.width, px(crate::email::LIST_WIDTH));
        assert!(sidebar.right() <= list.left() + px(1.));
        assert!(list.right() <= reading.left() + px(1.));
        assert!(reading.right() <= view.right() + px(1.));
        assert!(
            reading.size.width >= px(300.),
            "reading pane keeps usable width: {:?}",
            reading.size
        );
        assert!(visual.debug_bounds("email-empty-list").is_some());
        assert!(visual.debug_bounds("email-empty-reading").is_some());
        assert!(visual.debug_bounds("email-live-status").is_some());

        // Compose opens as a centered sheet inside the view and closes from
        // its own button without disturbing the three-pane geometry.
        let compose = visual.debug_bounds("email-new-message").expect("Compose");
        visual.simulate_click(compose.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        let panel = visual
            .debug_bounds("email-compose-panel")
            .expect("compose sheet");
        let card = visual
            .debug_bounds("email-compose-card")
            .expect("compose card");
        assert!(panel.left() >= view.left() - px(1.));
        assert!(panel.right() <= view.right() + px(1.));
        assert!(card.left() >= panel.left() && card.right() <= panel.right());
        assert!(card.top() >= panel.top() && card.bottom() <= panel.bottom());
        assert!(card.size.width >= px(400.));
        assert!(visual.debug_bounds("email-compose-send").is_some());
        let close = visual
            .debug_bounds("email-compose-close")
            .expect("close compose");
        visual.simulate_click(close.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("email-compose-panel").is_none());
        let sidebar_after = visual.debug_bounds("email-sidebar").unwrap();
        let list_after = visual.debug_bounds("email-list-pane").unwrap();
        assert_eq!(sidebar_after.size.width, px(crate::email::SIDEBAR_WIDTH));
        assert_eq!(list_after.size.width, px(crate::email::LIST_WIDTH));
    }
}
