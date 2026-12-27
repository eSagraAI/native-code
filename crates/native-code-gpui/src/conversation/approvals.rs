//! Permission requests use the queued-message shelf and its upward reveal.
//! MausBot-grade: each decision button leads with its keycap (A allow once,
//! S allow for this session, D deny), the card takes the keyboard only when
//! the composer is idle and hands it back when resolved, and every control
//! paints with the shared tokens and primitives.
use super::*;
use crate::{
    primitives::keycap,
    tokens::{control, radius, space},
};
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct State {
    current: RefCell<Option<String>>,
    motion: composer_shelf::Motion,
    /// The card's keyboard focus, created lazily on first render.
    focus: RefCell<Option<gpui::FocusHandle>>,
}

impl State {
    fn sync(&self, id: Option<&str>, animate: bool) {
        let mut current = self.current.borrow_mut();
        if current.as_deref() != id {
            *current = id.map(str::to_owned);
            if let Some(id) = id {
                self.motion.insert(id, true, animate);
            }
        }
        self.motion.retain(id.into_iter(), animate);
    }
}

impl Conversation {
    /// The card's keyboard focus, created lazily on first render.
    fn approval_focus(&self, cx: &mut Context<Self>) -> gpui::FocusHandle {
        self.approval_ui
            .focus
            .borrow_mut()
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    /// Keyboard focus follows the approval queue: a new request takes the
    /// keyboard only when the composer is idle (typing is never interrupted),
    /// and a resolved card hands it back. Runs in render, where the window is
    /// mutable; the shelf itself only paints.
    pub(super) fn sync_approval_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let front = self.approvals.front().map(|approval| approval.id.as_str());
        let previous = self.approval_ui.current.borrow().clone();
        if front == previous.as_deref() {
            return;
        }
        let focus = self.approval_focus(cx);
        match front {
            Some(_) => {
                if !self.input.focus_handle(cx).is_focused(window) {
                    window.focus(&focus, cx);
                }
            }
            None => {
                if focus.is_focused(window) {
                    let input = self.input.focus_handle(cx);
                    window.focus(&input, cx);
                }
            }
        }
    }

    pub(super) fn approval_shelf(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.composer_anchor.get().map(|bounds| bounds.size.width);
        self.approval_ui.sync(
            self.approvals.front().map(|approval| approval.id.as_str()),
            !cx.reduce_motion() && width.is_some(),
        );
        let Some(approval) = self.approvals.front() else {
            return div().into_any_element();
        };
        let mut ink = shell_fill();
        ink.a = 1.;
        let deny_id = approval.id.clone();
        let deny_key = approval.id.clone();
        let session_id = approval.id.clone();
        let session_key = approval.id.clone();
        let allow_id = approval.id.clone();
        let allow_key = approval.id.clone();
        let actions = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(space::SM))
            .child(
                approval_button("approval-deny", "Deny", 'D', false)
                    .text_color(content(0.55))
                    .hover(|s| {
                        s.bg(status_fail().opacity(0.12))
                            .border_color(status_fail().opacity(0.3))
                            .text_color(status_fail())
                    })
                    .active(|s| s.bg(content(0.12)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.decide_notification_request(&deny_id, Decision::Deny, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.decide_notification_request(&deny_key, Decision::Deny, cx);
                        }
                    })),
            )
            .when(approval.can_remember, |d| {
                d.child(
                    approval_button("approval-session", "Allow for this session", 'S', false)
                        .bg(content(0.06))
                        .border_color(content(0.1))
                        .hover(|s| s.bg(content(0.1)).border_color(content(0.16)))
                        .active(|s| s.bg(content(0.14)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.decide_notification_request(&session_id, Decision::Session, cx);
                        }))
                        .on_key_down(cx.listener(
                            move |this, event: &gpui::KeyDownEvent, _, cx| {
                                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                    cx.stop_propagation();
                                    this.decide_notification_request(
                                        &session_key,
                                        Decision::Session,
                                        cx,
                                    );
                                }
                            },
                        )),
                )
            })
            .child(
                approval_button("approval-allow", "Allow once", 'A', true)
                    .bg(content(1.))
                    .text_color(ink)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .hover(move |s| s.bg(content(0.85)).text_color(ink))
                    .active(move |s| s.bg(content(0.8)).text_color(ink))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.decide_notification_request(&allow_id, Decision::Allow, cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.decide_notification_request(&allow_key, Decision::Allow, cx);
                        }
                    })),
            );
        // The card owns the keyboard while it holds focus: A allows once, S
        // allows for the session, D denies, Escape returns to the composer.
        let focus = self.approval_focus(cx);
        let focused = focus.is_focused(window);
        let key_id = approval.id.clone();
        let can_remember = approval.can_remember;
        let queue = (self.approvals.len() > 1).then(|| format!("1 of {}", self.approvals.len()));
        let card = composer_shelf::card("approval-request", self.classic_layout)
            .role(Role::Group)
            .aria_label(approval.title.clone())
            .track_focus(&focus)
            .on_key_down(
                cx.listener(move |this, event: &gpui::KeyDownEvent, window, cx| {
                    let modifiers = &event.keystroke.modifiers;
                    if modifiers.platform || modifiers.control || modifiers.alt {
                        return;
                    }
                    let decision = match event.keystroke.key.as_str() {
                        "a" | "A" => Decision::Allow,
                        "s" | "S" if can_remember => Decision::Session,
                        "d" | "D" => Decision::Deny,
                        "escape" => {
                            let input = this.input.focus_handle(cx);
                            window.focus(&input, cx);
                            cx.stop_propagation();
                            return;
                        }
                        _ => return,
                    };
                    cx.stop_propagation();
                    this.decide_notification_request(&key_id, decision, cx);
                }),
            )
            // A visible accent-tinted edge while the card holds the keyboard.
            .when(focused, |d| d.border_color(composer_border(true)))
            .child(
                div()
                    .debug_selector(|| "approval-header".into())
                    .min_h(px(36.))
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(10.))
                    .py(px(3.))
                    .child(crate::interaction_ui::icon_tile(
                        "square-lock",
                        status_warn(),
                        26.,
                    ))
                    .child(
                        div()
                            .min_w(px(140.))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .flex()
                                    .min_w(px(0.))
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .line_height(px(13.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(content(0.45))
                                            .child("PERMISSION REQUEST"),
                                    )
                                    .when_some(queue, |d, queue| {
                                        d.child(crate::interaction_ui::pill(queue, content(0.55)))
                                    }),
                            )
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(content(0.92))
                                    .child(approval.title.clone()),
                            ),
                    )
                    .child(actions),
            )
            .when(!approval.detail.is_empty(), |card| {
                card.child(
                    div()
                        .id("approval-detail")
                        .role(Role::Label)
                        .aria_label(approval.detail.clone())
                        .mt(px(5.))
                        .mb(px(5.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(content(0.06))
                        .bg(content(0.025))
                        .px(px(10.))
                        .py(px(7.))
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .font_family(crate::fonts::mono())
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(content(0.75))
                        .child(approval.detail.clone()),
                )
            });
        let card_width = (width.unwrap_or_default() - px(16.)).max(px(0.));
        composer_shelf::shelf("approval-shelf")
            .debug_selector(|| "approval-shelf".into())
            .child(self.approval_ui.motion.card(card, card_width, window))
            .into_any_element()
    }
}

fn approval_button(
    id: &'static str,
    label: &'static str,
    key: char,
    filled: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .focus(crate::primitives::focus_ring)
        .cursor_pointer()
        .flex_shrink_0()
        .h(px(control::SM))
        .px(px(space::SM + 2.))
        .gap(px(space::SM))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .text_size(px(12.))
        .child(
            div()
                .debug_selector(move || format!("{id}-keycap"))
                .child(keycap(div().child(key.to_string()), filled)),
        )
        .child(label)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext, WindowHandle};
    use native_code_core::store::Store;
    use std::{sync::Mutex, time::Duration};

    fn conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
        let store = Store::open(Path::new(":memory:")).unwrap();
        let summary = store.create("codex", "/tmp").unwrap();
        cx.update(|cx| {
            input::bind(cx);
            cx.set_global(crate::settings::Preferences {
                composer_mascot: false,
                follow_up: "queue".into(),
                ..Default::default()
            });
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                    view.loaded = true;
                    view.summary.has_messages = true;
                    view.busy = true;
                    view.follow_ups.state.paused = true;
                    view
                })
            })
            .unwrap()
        })
    }

    fn request(id: &str, can_remember: bool) -> Approval {
        Approval {
            id: id.into(),
            title: "Run a command?".into(),
            detail: "git status --short".into(),
            can_remember,
        }
    }

    #[gpui::test]
    fn approval_shelf_slides_up_without_moving_the_composer_or_replaying_on_redraw(
        cx: &mut TestAppContext,
    ) {
        let window = conversation(cx);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        let input = visual.debug_bounds("composer-box").unwrap();
        for queued in [false, true] {
            window
                .update(visual, |view, _, cx| {
                    view.approvals.clear();
                    if queued {
                        view.enqueue_follow_up("A queued follow-up".into(), None, cx);
                        view.follow_ups.motion.elapsed(Duration::from_secs(1));
                    }
                    cx.notify();
                })
                .unwrap();
            visual.refresh().unwrap();
            window
                .update(visual, |view, _, cx| {
                    view.approvals
                        .push_back(request(if queued { "second" } else { "first" }, true));
                    cx.notify();
                })
                .unwrap();
            visual.refresh().unwrap();
            let start = visual.debug_bounds("approval-shelf").unwrap();
            assert!((start.top() - input.top()).abs() < px(1.));
            assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);

            window
                .update(visual, |view, _, cx| {
                    view.approval_ui.motion.elapsed(Duration::from_millis(40));
                    cx.notify();
                })
                .unwrap();
            visual.refresh().unwrap();
            let middle = visual.debug_bounds("approval-shelf").unwrap();
            assert!(middle.top() < start.top() - px(5.));
            assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);

            window
                .update(visual, |view, _, cx| {
                    view.approval_ui.motion.elapsed(Duration::from_secs(1));
                    cx.notify();
                })
                .unwrap();
            visual.refresh().unwrap();
            let settled = visual.debug_bounds("approval-shelf").unwrap();
            assert!(settled.top() < middle.top() - px(5.));
            assert_eq!(settled.bottom(), input.top());
            assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);
            window.update(visual, |_, _, cx| cx.notify()).unwrap();
            visual.refresh().unwrap();
            assert_eq!(visual.debug_bounds("approval-shelf").unwrap(), settled);
        }
        visual.update(|_, cx| cx.set_reduce_motion(true));
        window
            .update(visual, |view, _, cx| {
                view.approvals.clear();
                view.approvals.push_back(request("reduced-motion", true));
                cx.notify();
            })
            .unwrap();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("approval-shelf").unwrap().size.height > px(60.));
        assert_eq!(visual.debug_bounds("composer-box").unwrap(), input);
    }

    #[gpui::test]
    fn approval_shelf_buttons_resolve_each_request_with_the_selected_decision(
        cx: &mut TestAppContext,
    ) {
        let window = conversation(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (send, receive) = std::sync::mpsc::channel();
        window
            .update(cx, |view, _, cx| {
                view.controls = Some(send);
                view.approvals.extend([
                    request("once", true),
                    request("session", true),
                    request("denied", false),
                ]);
                cx.notify();
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        let header = visual.debug_bounds("approval-header").unwrap();
        for button in ["approval-deny", "approval-session", "approval-allow"] {
            let bounds = visual.debug_bounds(button).unwrap();
            assert!(
                bounds.top() >= header.top() && bounds.bottom() <= header.bottom(),
                "{button} shares the title row"
            );
        }
        for (button, id) in [
            ("approval-allow", "once"),
            ("approval-session", "session"),
            ("approval-deny", "denied"),
        ] {
            if id == "denied" {
                assert!(visual.debug_bounds("approval-session").is_none());
            }
            let bounds = visual.debug_bounds(button).unwrap();
            visual.simulate_click(bounds.center(), Default::default());
            visual.refresh().unwrap();
            let control = receive.try_recv().unwrap();
            assert_eq!(control.id, id);
            assert!(matches!(
                (id, control.decision),
                ("once", Decision::Allow)
                    | ("session", Decision::Session)
                    | ("denied", Decision::Deny)
            ));
            assert!(receive.try_recv().is_err());
        }
        assert!(visual.debug_bounds("approval-shelf").is_none());
        window
            .read_with(visual, |view, _| assert!(view.approvals.is_empty()))
            .unwrap();
    }

    #[gpui::test]
    fn approval_buttons_lead_with_their_keycap(cx: &mut TestAppContext) {
        let window = conversation(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        window
            .update(cx, |view, _, cx| {
                view.approvals.push_back(request("keycaps", true));
                cx.notify();
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        for keycap in [
            "approval-deny-keycap",
            "approval-session-keycap",
            "approval-allow-keycap",
        ] {
            assert!(
                visual.debug_bounds(keycap).is_some(),
                "{keycap} leads its button"
            );
        }
    }

    #[gpui::test]
    fn approval_keys_decide_when_the_card_holds_the_keyboard(cx: &mut TestAppContext) {
        let window = conversation(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (send, receive) = std::sync::mpsc::channel();
        window
            .update(cx, |view, window, cx| {
                view.controls = Some(send);
                // An idle composer: focus rests away from the input, so the
                // new card takes the keyboard on its own.
                let elsewhere = cx.focus_handle();
                window.focus(&elsewhere, cx);
                view.approvals.push_back(request("keys", true));
                cx.notify();
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        // The composer is idle, so the new card took the keyboard…
        window
            .update(visual, |view, window, cx| {
                assert!(view.approval_focus(cx).is_focused(window));
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "a");
        cx.run_until_parked();
        let control = receive.try_recv().unwrap();
        assert_eq!(control.id, "keys");
        assert!(matches!(control.decision, Decision::Allow));

        // Each keycap maps to its decision once the card holds focus again.
        for (key, id) in [("d", "deny-key"), ("s", "session-key")] {
            window
                .update(visual, |view, window, cx| {
                    view.approvals.push_back(request(id, true));
                    let focus = view.approval_focus(cx);
                    window.focus(&focus, cx);
                    cx.notify();
                })
                .unwrap();
            visual.refresh().unwrap();
            cx.simulate_keystrokes(window.into(), key);
            cx.run_until_parked();
            let control = receive.try_recv().unwrap();
            assert_eq!(control.id, id);
            match key {
                "d" => assert!(matches!(control.decision, Decision::Deny)),
                _ => assert!(matches!(control.decision, Decision::Session)),
            }
        }

        // Escape returns to the composer without deciding anything.
        window
            .update(visual, |view, window, cx| {
                view.approvals.push_back(request("escape-key", true));
                let focus = view.approval_focus(cx);
                window.focus(&focus, cx);
                cx.notify();
            })
            .unwrap();
        visual.refresh().unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        assert!(receive.try_recv().is_err(), "escape decides nothing");
        window
            .update(visual, |view, window, cx| {
                assert!(view.input.focus_handle(cx).is_focused(window));
            })
            .unwrap();
    }

    #[gpui::test]
    fn the_card_takes_the_keyboard_only_when_the_composer_is_idle(cx: &mut TestAppContext) {
        let window = conversation(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (send, _receive) = std::sync::mpsc::channel();
        window
            .update(cx, |view, _, cx| {
                // A live provider channel, so deciding actually resolves.
                view.controls = Some(send);
                cx.notify();
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();

        // Typing in the composer keeps the keyboard when a request arrives.
        window
            .update(visual, |view, window, cx| {
                let input = view.input.focus_handle(cx);
                window.focus(&input, cx);
                view.approvals.push_back(request("typing", true));
                cx.notify();
            })
            .unwrap();
        visual.refresh().unwrap();
        window
            .update(visual, |view, window, cx| {
                assert!(view.input.focus_handle(cx).is_focused(window));
                assert!(!view.approval_focus(cx).is_focused(window));
            })
            .unwrap();

        // An idle composer lets the card take the keyboard…
        window
            .update(visual, |view, window, cx| {
                view.approvals.clear();
                let elsewhere = cx.focus_handle();
                window.focus(&elsewhere, cx);
                view.approvals.push_back(request("idle", true));
                cx.notify();
            })
            .unwrap();
        visual.refresh().unwrap();
        window
            .update(visual, |view, window, cx| {
                assert!(view.approval_focus(cx).is_focused(window));
                assert!(!view.input.focus_handle(cx).is_focused(window));
            })
            .unwrap();

        // …and resolving hands it back to the composer.
        let allow = visual.debug_bounds("approval-allow").unwrap();
        visual.simulate_click(allow.center(), Default::default());
        visual.refresh().unwrap();
        window
            .update(visual, |view, window, cx| {
                assert!(view.input.focus_handle(cx).is_focused(window));
                assert!(view.approvals.is_empty());
            })
            .unwrap();
    }
}
