//! Floating per-thread conversation opened from the dock.
//!
//! The popup renders the session's existing `Conversation` entity, so the
//! transcript, streaming and composer stay in sync with the workspace. While
//! it is open the workspace pane shows a placeholder instead of drawing the
//! same conversation in two windows.
use super::live_agents::live_elapsed;
use super::*;
use gpui::{
    AnyElement, Context, Subscription, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    point, size,
};

const POPUP_WIDTH: f32 = 600.;
const POPUP_HEIGHT: f32 = 680.;
const POPUP_MIN_WIDTH: f32 = 420.;
const POPUP_MIN_HEIGHT: f32 = 420.;
const POPUP_GAP: f32 = 64.;
const POPUP_MARGIN: f32 = 16.;
/// Tailwind emerald-400, shared with the dock's done state.
const EMERALD: u32 = 0x34d399;

pub(crate) struct ThreadPopupView {
    owner: gpui::WeakEntity<Shell>,
    session: i64,
    focus_on_open: bool,
    focused: bool,
    window_configured: bool,
    window_title: String,
    _observe: Option<Subscription>,
}

fn header_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
) -> gpui::Stateful<gpui::Div> {
    icon_button_hover(id, label, path, 0.08)
        .size(px(28.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn drag(window: &mut Window) {
    #[cfg(not(target_os = "windows"))]
    window.start_window_move();
    #[cfg(target_os = "windows")]
    let _ = window;
}

fn state_label(state: &str) -> &'static str {
    match state {
        "thinking" => "Thinking",
        "working" => "Working",
        "waiting" => "Needs approval",
        "blocked" => "Blocked",
        "done" => "Done",
        _ => "Idle",
    }
}

fn state_color(state: &str) -> gpui::Hsla {
    match state {
        "waiting" | "blocked" | "thinking" | "working" => accent_color(),
        "done" => rgb(EMERALD).into(),
        _ => content(0.45),
    }
}

impl ThreadPopupView {
    pub(crate) fn new(
        owner: gpui::WeakEntity<Shell>,
        session: i64,
        focus_on_open: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = owner
            .upgrade()
            .map(|shell| cx.observe(&shell, |_, _, cx| cx.notify()));
        Self {
            owner,
            session,
            focus_on_open,
            focused: false,
            window_configured: false,
            window_title: String::new(),
            _observe: observe,
        }
    }

    /// Closes this popup and drops its entry from the shell's map.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        let id = self.session;
        window.remove_window();
        let app: &mut App = cx;
        app.defer(move |cx| {
            let _ = owner.update(cx, |shell, cx| {
                if shell.thread_popups.remove(&id).is_some() {
                    shell.invalidate_chrome(cx);
                    cx.notify();
                }
            });
        });
    }

    /// Closes the popup and brings the thread forward in the workspace.
    fn open_in_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        let id = self.session;
        window.remove_window();
        let app: &mut App = cx;
        app.defer(move |cx| {
            let _ = owner.update(cx, |shell, cx| {
                shell.thread_popups.remove(&id);
                shell.dock_open_thread(id, cx);
                shell.invalidate_chrome(cx);
                cx.notify();
            });
        });
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self
            .owner
            .upgrade()
            .and_then(|shell| shell.read(cx).sessions.get(&self.session).cloned())
        {
            chat.update(cx, |view, cx| view.stop_if_busy(cx));
        }
    }
}

impl Render for ThreadPopupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.window_configured {
            self.window_configured = true;
            crate::window_style::borderless_popup(window);
            // The view has no window of its own until it is drawn, so an update
            // through it could reach the main one.
            let handle = window.window_handle();
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let _ = handle.update(cx, |_, window, _| {
                    crate::window_style::borderless_popup(window);
                });
            })
            .detach();
        }
        let Some(owner) = self.owner.upgrade() else {
            return div().into_any_element();
        };
        if self.focus_on_open
            && !self.focused
            && let Some(chat) = owner.read(cx).sessions.get(&self.session).cloned()
        {
            self.focused = true;
            self.focus_on_open = false;
            window.activate_window();
            let focus = chat.read(cx).input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        let (chat, title, project, provider, state, elapsed, missing) = {
            let shell = owner.read(cx);
            let chat = shell.sessions.get(&self.session).cloned();
            let summary = shell.session_summaries.get(&self.session).cloned();
            let cwd = summary.as_ref().map(|s| s.cwd.clone()).unwrap_or_default();
            let project = shell.project_label(&cwd);
            let provider = summary
                .as_ref()
                .map(|s| s.provider.clone())
                .unwrap_or_default();
            let title = chat
                .as_ref()
                .map(|c| c.read(cx).display_title())
                .or_else(|| summary.as_ref().map(|s| s.title.clone()))
                .unwrap_or_else(|| "Thread".into());
            let now = native_code_core::time::now_ms();
            let (state, elapsed) = match &chat {
                Some(chat) => {
                    let view = chat.read(cx);
                    let state = view.bot_state();
                    let elapsed = matches!(state, "thinking" | "working")
                        .then(|| view.transcript.read(cx).live_turn(&cwd).1)
                        .flatten()
                        .map(|at| live_elapsed(now.saturating_sub(at)));
                    (state, elapsed)
                }
                None => ("idle", None),
            };
            let missing = chat.is_none() && !shell.session_summaries.contains_key(&self.session);
            (chat, title, project, provider, state, elapsed, missing)
        };
        crate::platform::name_window(window, &mut self.window_title, title.as_ref());
        let busy = matches!(state, "thinking" | "working" | "waiting");
        let color = state_color(state);
        let light = is_light();
        div()
            .id("thread-popup")
            .size_full()
            .rounded(px(16.))
            .overflow_hidden()
            .border_1()
            .border_color(content(if light { 0.14 } else { 0.12 }))
            .bg(floating_fill())
            .text_color(content(1.))
            .font_family(crate::fonts::UI)
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_3()
                    .pr_2()
                    .py_2()
                    .border_b_1()
                    .border_color(content(0.08))
                    .child(
                        // Only the title strip drags; the buttons stay clickable.
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .gap_2()
                            .window_control_area(WindowControlArea::Drag)
                            .on_mouse_down(MouseButton::Left, |_, window, _| drag(window))
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex_shrink_0()
                                    .rounded(px(8.))
                                    .bg(content(0.05))
                                    .border_1()
                                    .border_color(content(0.07))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(provider_icon(&provider, 16.)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .justify_center()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(13.))
                                            .line_height(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(0.96))
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(10.5))
                                            .line_height(px(14.))
                                            .text_color(content(0.45))
                                            .child(project),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .h(px(24.))
                            .px_2()
                            .rounded_full()
                            .border_1()
                            .border_color(color.opacity(0.28))
                            .bg(color.opacity(0.1))
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().size(px(6.)).rounded_full().bg(color))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(color)
                                    .child(state_label(state)),
                            )
                            .children(elapsed.map(|elapsed| {
                                div()
                                    .text_size(px(10.5))
                                    .text_color(content(0.5))
                                    .child(format!("· {elapsed}"))
                            })),
                    )
                    .when(busy, |d| {
                        d.child(
                            header_button("thread-popup-stop", "Stop thread", "stop")
                                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                        )
                    })
                    .child(
                        header_button(
                            "thread-popup-open",
                            "Open in the workspace",
                            "external-link",
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_in_workspace(window, cx);
                        })),
                    )
                    .child(
                        header_button(
                            "thread-popup-close",
                            "Close and return to the dock",
                            "close",
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close(window, cx);
                        })),
                    ),
            )
            .child(match chat {
                Some(chat) => div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(chat)
                    .into_any_element(),
                None => div()
                    .flex_1()
                    .min_h_0()
                    .px_8()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(content(0.6))
                            .text_center()
                            .child(if missing {
                                "This thread is no longer available."
                            } else {
                                "Loading conversation…"
                            }),
                    )
                    .into_any_element(),
            })
            .into_any_element()
    }
}

impl Shell {
    /// Whether a session can be detached into a thread popup: it must exist
    /// and must not be a Bot's own hidden conversation.
    pub(super) fn thread_popup_allowed(&self, id: i64, cx: &App) -> bool {
        self.session_summaries.contains_key(&id)
            && !self.deleting.contains(&id)
            && !self
                .bots
                .as_ref()
                .is_some_and(|m| m.read(cx).is_bot_session(id))
    }

    /// Whether the workspace should stand in for this session because a
    /// floating popup owns its conversation. Closed windows are removed by
    /// the shell's `on_window_closed` observer.
    pub(super) fn thread_popup_shows(&mut self, id: i64, _cx: &mut Context<Self>) -> bool {
        self.thread_popups.contains_key(&id)
    }

    /// Opens the single floating popup for `id`, or raises the existing one.
    /// `focus` is true for a user action; automatic opens must pass false.
    pub(super) fn open_thread_popup(
        &mut self,
        id: i64,
        focus: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.thread_popup_allowed(id, cx) {
            return false;
        }
        if let Some(handle) = self.thread_popups.get(&id).copied() {
            if handle
                .update(cx, |_, window, _| window.is_visible())
                .unwrap_or(false)
            {
                if focus {
                    // The next render activates the window once and focuses
                    // its composer; activating here too queued two foreground
                    // requests per click.
                    let _ = handle.update(cx, |view, _, cx| {
                        view.focus_on_open = true;
                        view.focused = false;
                        cx.notify();
                    });
                }
                return true;
            }
            self.thread_popups.remove(&id);
        }
        if self.thread_popups_opening.contains(&id) {
            return true;
        }
        if self.ensure_session(id, cx).is_none() {
            return false;
        }
        let display = cx.primary_display();
        let area = display.as_ref().map(|d| d.visible_bounds());
        let width = area
            .map(|a| f32::from((a.size.width - px(POPUP_MARGIN * 2.)).max(px(POPUP_MIN_WIDTH))))
            .unwrap_or(POPUP_WIDTH)
            .min(POPUP_WIDTH);
        let height = area
            .map(|a| {
                f32::from(
                    (a.size.height - px(POPUP_GAP + POPUP_MARGIN * 2.)).max(px(POPUP_MIN_HEIGHT)),
                )
            })
            .unwrap_or(POPUP_HEIGHT)
            .min(POPUP_HEIGHT);
        let offset = px((self.thread_popups.len() % 6) as f32 * 28.);
        let bounds = match area {
            Some(a) => Bounds {
                origin: point(
                    a.origin.x + (a.size.width - px(width)) / 2. + offset,
                    a.origin.y + px(POPUP_GAP) + offset,
                ),
                size: size(px(width), px(height)),
            },
            None => Bounds::centered(None, size(px(width), px(height)), cx),
        };
        let (kind, window_decorations) = crate::platform::chat_window();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(POPUP_MIN_WIDTH), px(POPUP_MIN_HEIGHT))),
            titlebar: None,
            kind,
            window_decorations,
            focus,
            is_resizable: true,
            is_movable: true,
            is_minimizable: false,
            display_id: display.map(|d| d.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("ai.esagra.nativecode.thread".into()),
            icon: crate::platform::window_icon(),
            ..Default::default()
        };
        let owner = cx.entity().downgrade();
        self.thread_popups_opening.insert(id);
        // Opening a window draws its root immediately; defer so the view can
        // read the shell without re-entering its mutable update.
        let app: &mut App = cx;
        app.defer(move |cx| {
            let result = cx.open_window(options, |window, cx| {
                #[cfg(all(target_os = "macos", not(test)))]
                crate::traffic_lights::floating_panel(window, true);
                #[cfg(any(not(target_os = "macos"), test))]
                let _ = window;
                cx.new(|cx| ThreadPopupView::new(owner.clone(), id, focus, cx))
            });
            let _ = owner.update(cx, |shell, cx| {
                shell.thread_popups_opening.remove(&id);
                match result {
                    Ok(handle) => {
                        shell.thread_popups.insert(id, handle);
                        shell.invalidate_chrome(cx);
                    }
                    Err(error) => shell.error = Some(error.to_string()),
                }
                cx.notify();
            });
        });
        cx.notify();
        true
    }

    /// Closes a thread popup programmatically (placeholder's "Show here" and
    /// tests); the window's own buttons close it directly.
    pub(super) fn close_thread_popup(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(handle) = self.thread_popups.remove(&id) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
            self.invalidate_chrome(cx);
            cx.notify();
        }
    }

    /// The dock's popup action: detach this thread, focusing its window.
    pub(super) fn dock_open_thread_popup(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.open_thread_popup(id, true, cx) {
            self.dock_open_thread(id, cx);
        }
    }

    /// Stands in for a session whose conversation a thread popup is drawing.
    pub(super) fn thread_popup_placeholder(
        &mut self,
        id: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self
            .sessions
            .get(&id)
            .map(|chat| chat.read(cx).display_title())
            .or_else(|| self.session_summaries.get(&id).map(|s| s.title.clone()))
            .unwrap_or_else(|| "This thread".into());
        div()
            .flex_1()
            .min_h_0()
            .px_8()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(icon("app-window", 28.).text_color(content(0.35)))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(content(0.6))
                    .text_center()
                    .child(format!("{title} is open in a floating window")),
            )
            .child(
                crate::settings::widgets::secondary_button(
                    "thread-popup-show-here",
                    "Show here",
                    false,
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_thread_popup(id, cx);
                    if let Some(chat) = this.sessions.get(&id).cloned() {
                        window.focus(&chat.read(cx).input.focus_handle(cx), cx);
                    }
                    cx.notify();
                })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use crate::shell::tests::window;
    use gpui::TestAppContext;

    #[gpui::test]
    fn one_popup_per_thread_reuses_and_cleans_up(cx: &mut TestAppContext) {
        let (window, first, second) = window(cx);
        // Detach the first thread without stealing focus (automatic open);
        // a second request before the deferred open runs is coalesced.
        window
            .update(cx, |shell, _, cx| {
                assert!(shell.open_thread_popup(first, false, cx));
                assert!(shell.open_thread_popup(first, true, cx));
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                assert_eq!(shell.thread_popups.len(), 1);
                assert!(shell.thread_popup_shows(first, cx));
                assert!(!shell.thread_popup_shows(second, cx));
                // A second thread gets its own window.
                assert!(shell.open_thread_popup(second, true, cx));
            })
            .unwrap();
        cx.run_until_parked();
        let first_handle = window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.thread_popups.len(), 2);
                shell.thread_popups[&first]
            })
            .unwrap();
        // Re-opening the same thread keeps the same window.
        window
            .update(cx, |shell, _, cx| {
                assert!(shell.open_thread_popup(first, true, cx));
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.thread_popups.len(), 2);
                assert_eq!(shell.thread_popups[&first], first_handle);
            })
            .unwrap();
        // Closing removes the entry and lets the workspace draw it again.
        window
            .update(cx, |shell, _, cx| {
                shell.close_thread_popup(first, cx);
                assert!(!shell.thread_popups.contains_key(&first));
                assert!(!shell.thread_popup_shows(first, cx));
                assert!(shell.thread_popup_shows(second, cx));
                shell.close_thread_popup(second, cx);
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, _| {
                assert!(shell.thread_popups.is_empty());
            })
            .unwrap();
    }

    #[gpui::test]
    fn popup_opens_only_existing_non_bot_threads(cx: &mut TestAppContext) {
        let (window, first, _) = window(cx);
        window
            .update(cx, |shell, _, cx| {
                assert!(shell.thread_popup_allowed(first, cx));
                assert!(!shell.thread_popup_allowed(9_999_999, cx));
                assert!(!shell.open_thread_popup(9_999_999, false, cx));
                // A Bot's own chat session is not a thread popup target.
                let session = shell.sessions[&first].read(cx).summary.id;
                shell
                    .bot_manager()
                    .update(cx, |bots, _| bots.roster.hidden_sessions.push(session));
                assert!(!shell.thread_popup_allowed(first, cx));
                assert!(!shell.open_thread_popup(first, false, cx));
            })
            .unwrap();
    }

    #[gpui::test]
    fn closing_the_window_through_the_os_removes_the_entry(cx: &mut TestAppContext) {
        let (window, first, _) = window(cx);
        window
            .update(cx, |shell, _, cx| {
                assert!(shell.open_thread_popup(first, false, cx));
            })
            .unwrap();
        cx.run_until_parked();
        let handle = window
            .update(cx, |shell, _, _| shell.thread_popups[&first])
            .unwrap();
        handle
            .update(cx, |_, window, _| window.remove_window())
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                assert!(shell.thread_popups.is_empty());
                assert!(!shell.thread_popup_shows(first, cx));
            })
            .unwrap();
    }
}
