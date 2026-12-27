//! Pending approval/question cards and request-level announcement bookkeeping.
use crate::theme::*;
use gpui::{Context, EventEmitter, Role, div, prelude::*, px};
use native_code_core::agent::Decision;
use std::{
    collections::{HashMap, HashSet},
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum InputKind {
    Approval,
    Question,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PendingInput {
    pub request_id: String,
    pub kind: InputKind,
    pub label: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct SessionInputs {
    pub session_id: String,
    pub title: String,
    /// Provider key accepted by `theme::provider_icon`.
    pub provider: String,
    pub harness: String,
    /// Approvals in transcript order, followed by the pending question(s).
    pub pending: Vec<PendingInput>,
    pub inbox_ask: bool,
    pub orchestration_worker: bool,
    /// Active tab, focused pane, and focused composer must all match.
    pub conversation_focused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct InputKey {
    pub session_id: String,
    pub kind: InputKind,
    pub request_id: String,
}
impl SessionInputs {
    fn key(&self, input: &PendingInput) -> InputKey {
        InputKey {
            session_id: self.session_id.clone(),
            kind: input.kind,
            request_id: input.request_id.clone(),
        }
    }
    fn notice(&self) -> Option<&PendingInput> {
        self.pending
            .iter()
            .find(|p| p.kind == InputKind::Question)
            .or_else(|| {
                self.pending
                    .iter()
                    .rev()
                    .find(|p| p.kind == InputKind::Approval)
            })
    }
}

pub(crate) enum Action {
    OpenSession {
        session_id: String,
    },
    Decide {
        session_id: String,
        request_id: String,
        decision: Decision,
    },
}

/// Mirrors useInputNotifications: coalesce each update per session, retain
/// unannounced requests, and forget resolved keys. Mark before policy checks.
#[derive(Default)]
pub(crate) struct InputAnnouncements {
    notified: HashSet<InputKey>,
}
impl InputAnnouncements {
    pub(crate) fn reconcile(
        &mut self,
        sessions: &[SessionInputs],
    ) -> Vec<(SessionInputs, PendingInput)> {
        let pending: HashSet<_> = sessions
            .iter()
            .filter(|s| !s.inbox_ask)
            .flat_map(|s| s.pending.iter().map(|p| s.key(p)))
            .collect();
        self.notified.retain(|key| pending.contains(key));
        let mut announcements = Vec::new();
        for session in sessions.iter().filter(|s| !s.inbox_ask) {
            if let Some(input) = session
                .pending
                .iter()
                .find(|p| !self.notified.contains(&session.key(p)))
            {
                self.notified.insert(session.key(input));
                announcements.push((session.clone(), input.clone()));
            }
        }
        announcements
    }
}

#[derive(Default)]
pub(crate) struct ApprovalNotices {
    notices: Vec<(SessionInputs, PendingInput)>,
    occurred: HashMap<InputKey, SystemTime>,
}
impl EventEmitter<Action> for ApprovalNotices {}
impl ApprovalNotices {
    /// Observe pending requests from session events even while the window is
    /// occluded. Policy must retain this first observation until resolution.
    pub(crate) fn track_pending(&mut self, sessions: &[SessionInputs]) {
        let now = SystemTime::now();
        let pending: HashSet<_> = sessions
            .iter()
            .flat_map(|session| session.pending.iter().map(|input| session.key(input)))
            .collect();
        self.occurred.retain(|key, _| pending.contains(key));
        for key in pending {
            self.occurred.entry(key).or_insert(now);
        }
    }
    /// `allows` must apply known-project + agentInput project policy using the
    /// original occurrence timestamp, so resuming cannot revive muted requests.
    pub(crate) fn sync(
        &mut self,
        sessions: &[SessionInputs],
        mut allows: impl FnMut(&SessionInputs, SystemTime) -> bool,
        cx: &mut Context<Self>,
    ) {
        self.track_pending(sessions);
        let previous = std::mem::take(&mut self.notices);
        for session in sessions {
            if session.inbox_ask || session.orchestration_worker || session.conversation_focused {
                continue;
            }
            let Some(input) = session.notice() else {
                continue;
            };
            let key = session.key(input);
            let occurred = *self.occurred.entry(key).or_insert_with(SystemTime::now);
            if allows(session, occurred) {
                self.notices.push((session.clone(), input.clone()));
            }
        }
        // Shell syncs on every render; notifying unchanged notices would
        // dirty the shell again and redraw the window every frame.
        if self.notices != previous {
            cx.notify();
        }
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.notices.is_empty()
    }
}
impl Render for ApprovalNotices {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .children(
                self.notices
                    .iter()
                    .enumerate()
                    .map(|(ix, (session, input))| {
                        let open_id = session.session_id.clone();
                        let allow_session = session.session_id.clone();
                        let deny_session = session.session_id.clone();
                        let allow_request = input.request_id.clone();
                        let deny_request = input.request_id.clone();
                        let allow_key_session = session.session_id.clone();
                        let allow_key_request = input.request_id.clone();
                        let deny_key_session = session.session_id.clone();
                        let deny_key_request = input.request_id.clone();
                        let tone = crate::status::State::NeedsYou.tone();
                        let (glyph, overline, kind_label) = match input.kind {
                            InputKind::Question => {
                                ("message-square", "QUESTION FROM THE AGENT", "Question")
                            }
                            InputKind::Approval => ("shield-alert", "APPROVAL REQUEST", "Approval"),
                        };
                        super::surface::glass_frame()
                            .id(("approval-toast", ix))
                            .role(Role::Status)
                            .w_full()
                            .occlude()
                            .border_color(content(0.12))
                            .bg(if is_light() {
                                floating_fill()
                            } else {
                                content(0.03)
                            })
                            .child(
                                div()
                                    .id(("approval-toast-open", ix))
                                    .role(Role::Button)
                                    .cursor_pointer()
                                    .px(px(12.))
                                    .pt(px(11.))
                                    .pb(px(10.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(7.))
                                    .hover(|s| s.bg(content(0.04)))
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(Action::OpenSession {
                                            session_id: open_id.clone(),
                                        })
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(9.))
                                            .min_w(px(0.))
                                            .child(crate::interaction_ui::icon_tile(
                                                glyph, tone, 28.,
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.))
                                                    .flex()
                                                    .flex_col()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap(px(6.))
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .text_size(px(10.))
                                                                    .line_height(px(13.))
                                                                    .font_weight(
                                                                        gpui::FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(content(0.45))
                                                                    .child(overline),
                                                            )
                                                            .child(crate::interaction_ui::pill(
                                                                kind_label, tone,
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(12.5))
                                                            .line_height(px(17.))
                                                            .font_weight(gpui::FontWeight::MEDIUM)
                                                            .text_color(content(0.78))
                                                            .child(session.title.clone()),
                                                    ),
                                            )
                                            .child(
                                                icon("chevron-right", 12.)
                                                    .flex_shrink_0()
                                                    .text_color(content(0.3)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .pl(px(37.))
                                            .text_size(px(12.5))
                                            .line_height(px(18.))
                                            .line_clamp(3)
                                            .text_color(content(0.84))
                                            .child(input.label.clone()),
                                    )
                                    .child(
                                        div()
                                            .pl(px(37.))
                                            .flex()
                                            .items_center()
                                            .gap(px(5.))
                                            .text_size(px(10.5))
                                            .line_height(px(14.))
                                            .text_color(content(0.42))
                                            .child(provider_icon(&session.provider, 12.))
                                            .child(session.harness.clone()),
                                    ),
                            )
                            .when(input.kind == InputKind::Approval, |card| {
                                card.child(
                                    div()
                                        .flex()
                                        .gap(px(6.))
                                        .border_t_1()
                                        .border_color(content(0.06))
                                        .px(px(12.))
                                        .py(px(9.))
                                        .child(
                                            div()
                                                .id(("approval-toast-allow", ix))
                                                .role(Role::Button)
                                                .aria_label("Allow")
                                                .tab_index(0)
                                                .focus(crate::primitives::focus_ring)
                                                .cursor_pointer()
                                                .flex_1()
                                                .h(px(30.))
                                                .rounded(px(8.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .bg(content(1.))
                                                .text_color({
                                                    let mut color = shell_fill();
                                                    color.a = 1.;
                                                    color
                                                })
                                                .hover(|s| s.bg(content(0.86)))
                                                .child("Allow")
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.emit(Action::Decide {
                                                        session_id: allow_session.clone(),
                                                        request_id: allow_request.clone(),
                                                        decision: Decision::Allow,
                                                    })
                                                }))
                                                .on_key_down(cx.listener(
                                                    move |_, event: &gpui::KeyDownEvent, _, cx| {
                                                        if matches!(
                                                            event.keystroke.key.as_str(),
                                                            "enter" | "space"
                                                        ) {
                                                            cx.emit(Action::Decide {
                                                                session_id: allow_key_session
                                                                    .clone(),
                                                                request_id: allow_key_request
                                                                    .clone(),
                                                                decision: Decision::Allow,
                                                            });
                                                            cx.stop_propagation();
                                                        }
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .id(("approval-toast-deny", ix))
                                                .role(Role::Button)
                                                .aria_label("Deny")
                                                .tab_index(0)
                                                .focus(crate::primitives::focus_ring)
                                                .cursor_pointer()
                                                .flex_1()
                                                .h(px(30.))
                                                .rounded(px(8.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(12.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .border_1()
                                                .border_color(content(0.12))
                                                .bg(content(0.055))
                                                .text_color(content(0.82))
                                                .hover(|s| {
                                                    s.bg(status_fail().opacity(0.12))
                                                        .text_color(status_fail())
                                                })
                                                .child("Deny")
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.emit(Action::Decide {
                                                        session_id: deny_session.clone(),
                                                        request_id: deny_request.clone(),
                                                        decision: Decision::Deny,
                                                    })
                                                }))
                                                .on_key_down(cx.listener(
                                                    move |_, event: &gpui::KeyDownEvent, _, cx| {
                                                        if matches!(
                                                            event.keystroke.key.as_str(),
                                                            "enter" | "space"
                                                        ) {
                                                            cx.emit(Action::Decide {
                                                                session_id: deny_key_session
                                                                    .clone(),
                                                                request_id: deny_key_request
                                                                    .clone(),
                                                                decision: Decision::Deny,
                                                            });
                                                            cx.stop_propagation();
                                                        }
                                                    },
                                                )),
                                        ),
                                )
                            })
                    }),
            )
    }
}
