//! The one line every piece of agent activity is told in: a mark, a few human
//! words, how it stands and, behind it, the technical detail.
//!
//! Work in a connected app and a background job that failed sit on a soft
//! surface in the flow of the chat, and neighbours share that surface. The
//! same line drops the surface inside a phase, an unfolded turn or a Bot's
//! activity panel, where a rail already holds the steps together.
use super::{Body, TranscriptView, UiRow, tasks};
use crate::status::State;
use crate::theme::*;
use gpui::{
    AnyElement, Context, Div, FontWeight, Role, SharedString, Transformation, div, percentage,
    prelude::*, px,
};
use std::time::Duration;

/// How far the surface reaches past the column on each side: as far as the
/// reply's bubble, so their edges meet and its mark still lines up with the
/// tiles of the phases above and below.
const BLEED: f32 = 14.;
/// What is left of that inside the surface's border.
const PAD: f32 = BLEED - 1.;
const RADIUS: f32 = 12.;
/// Technical detail scrolls past this height instead of flooding the chat.
const DETAIL_MAX: f32 = 260.;

/// Which ends of the shared surface this row closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Seat {
    /// On a surface of its own or joined to its neighbours'.
    Surface { first: bool, last: bool },
    /// On a rail, with no surface.
    Rail,
}

/// Rows that sit on a surface when nothing else holds them.
fn seated(row: &UiRow) -> bool {
    !row.work && !row.in_phase() && matches!(row.body, Body::Connector(_) | Body::Job { .. })
}
pub(super) fn seat(rows: &[UiRow], ix: usize, inline: bool) -> Seat {
    if inline || !seated(&rows[ix]) {
        return Seat::Rail;
    }
    Seat::Surface {
        first: ix == 0 || !seated(&rows[ix - 1]),
        last: !rows.get(ix + 1).is_some_and(seated),
    }
}

pub(super) struct ActivityRow {
    /// Names the row's elements and test selectors: `{kind}-row-{start}`.
    pub kind: &'static str,
    pub start: usize,
    pub seat: Seat,
    pub state: State,
    /// The brand or work mark; steps on a phase's rail have none.
    pub mark: Option<AnyElement>,
    /// Who the row is about, ahead of what happened.
    pub subject: Option<SharedString>,
    pub phrase: String,
    /// A quiet second line: what went wrong.
    pub note: Option<String>,
    /// Quiet facts at the end of the line, in order.
    pub facts: Vec<String>,
    /// Keys the disclosure; the row whose height changes with it.
    pub detail: Option<(String, usize)>,
}

/// The state at the end of a line. Success stays quiet: it is what the reader
/// expects, so only trouble and work in flight take colour or motion.
pub(super) fn state_mark(
    id: (&'static str, usize),
    state: State,
    moving: bool,
    side: f32,
) -> AnyElement {
    if state == State::Running && moving {
        return div()
            .size(px(side))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(crate::session_mark::spinner(
                gpui::ElementId::from(id),
                crate::pulse::Rate::Half,
            ))
            .into_any_element();
    }
    let (glyph, ink) = match state {
        State::Running => ("circle-dashed", content(0.45)),
        State::Failed => ("alert-circle", State::Failed.tone()),
        State::Cancelled => ("minus", content(0.45)),
        State::Waiting => ("clock", content(0.45)),
        _ => ("check", content(0.42)),
    };
    icon(glyph, side)
        .flex_shrink_0()
        .text_color(ink)
        .into_any_element()
}

pub(super) fn state_word(state: State) -> &'static str {
    match state {
        State::Running => "running",
        State::Failed => "failed",
        State::Cancelled => "cancelled",
        State::Waiting => "waiting",
        _ => "completed",
    }
}

/// A labelled piece of the technical detail.
pub(super) fn field(selector: String, label: &'static str, value: AnyElement) -> Div {
    div()
        .debug_selector(move || selector.clone())
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(3.))
        .child(
            div()
                .text_size(px(11.))
                .line_height(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.45))
                .child(label),
        )
        .child(value)
}
/// The same for a short value: its label sits beside it, so a list of them
/// reads as a table.
pub(super) fn pair(selector: String, label: &'static str, value: AnyElement) -> Div {
    div()
        .debug_selector(move || selector.clone())
        .min_w_0()
        .flex()
        .items_start()
        .child(
            div()
                .w(px(62.))
                .flex_shrink_0()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.45))
                .child(label),
        )
        .child(div().min_w_0().flex_1().child(value))
}
/// Prose-like values wrap in the reading face; they are not code.
pub(super) fn value(text: impl Into<SharedString>, ink: gpui::Hsla) -> AnyElement {
    div()
        .min_w_0()
        .text_size(px(12.5))
        .line_height(px(18.))
        .text_color(ink)
        .child(text.into())
        .into_any_element()
}

impl TranscriptView {
    /// The line itself plus its animated detail. `detail` is only asked for
    /// while the disclosure is open or closing.
    pub(super) fn activity_row(
        &mut self,
        row: ActivityRow,
        detail: impl FnOnce(&mut Self, &mut Context<Self>) -> Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ActivityRow {
            kind,
            start,
            seat,
            state,
            mark,
            subject,
            phrase,
            note,
            facts,
            detail: disclosure,
        } = row;
        let on_surface = matches!(seat, Seat::Surface { .. });
        let marked = mark.is_some();
        let failed = state == State::Failed;
        let running = state == State::Running;
        let moving = !cx.reduce_motion();
        let open = disclosure
            .as_ref()
            .is_some_and(|(key, _)| self.agent_panels.part_open(key, false));
        let rotation = disclosure
            .as_ref()
            .map_or(0., |(key, _)| self.agent_panels.progress(key, open).2);
        let word = state_word(state);
        let mut aria = subject
            .as_ref()
            .map_or_else(|| phrase.clone(), |subject| format!("{subject}: {phrase}"));
        if let Some(note) = &note {
            aria.push_str(&format!(". {note}"));
        }
        if running {
            aria.push_str(", in progress");
        }
        let group = SharedString::from(format!("{kind}-row-{start}"));
        let words: AnyElement = if running {
            let text = format!("{phrase}…");
            if moving {
                crate::activity::shimmer(text, self.started_at.elapsed().as_secs_f32())
            } else {
                div().child(text).into_any_element()
            }
        } else {
            div().child(phrase).into_any_element()
        };
        let line = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap(px(6.))
            .when_some(subject, |d, subject| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(content(if on_surface { 0.95 } else { 0.8 }))
                        .child(subject),
                )
            })
            .child(
                div()
                    .debug_selector(move || format!("{kind}-phrase-{start}"))
                    .min_w_0()
                    .truncate()
                    .text_color(if failed {
                        State::Failed.tone()
                    } else {
                        content(if on_surface { 0.68 } else { 0.6 })
                    })
                    .child(words),
            );
        let text = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .child(line)
            .when_some(note, |d, note| {
                d.child(
                    div()
                        .debug_selector(move || format!("{kind}-note-{start}"))
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .line_height(px(18.))
                        .text_color(content(0.6))
                        .child(note),
                )
            });
        let mut header = div()
            .id((group.clone(), start))
            .debug_selector(move || format!("{kind}-row-{start}"))
            .group(group.clone())
            .aria_label(aria)
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.5))
            .line_height(px(20.))
            .map(|d| match seat {
                Seat::Surface { first, last } => d
                    .px(px(PAD))
                    .py(px(8.))
                    // Hover and focus follow the shared surface's outline.
                    .when(first, |d| d.rounded_t(px(RADIUS - 1.)))
                    .when(last && !open, |d| d.rounded_b(px(RADIUS - 1.))),
                Seat::Rail => d.mx(px(-6.)).px(px(6.)).py(px(4.)).rounded(px(6.)),
            })
            .when_some(mark, |d, mark| {
                d.child(
                    div()
                        .w(px(crate::tab_tile::ACTIVITY_TILE.w))
                        .h(px(20.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(mark),
                )
            })
            .child(text)
            .children(facts.into_iter().map(|fact| {
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .font_features(crate::right_panel::tabular())
                    .text_color(content(0.45))
                    .child(fact)
            }))
            .child(
                div()
                    .debug_selector(move || format!("{kind}-state-{start}-{word}"))
                    .flex_shrink_0()
                    .child(state_mark((kind, start), state, moving, 14.)),
            );
        header = match &disclosure {
            Some((key, anchor)) => {
                let (key, anchor) = (key.clone(), *anchor);
                header
                    .role(Role::Button)
                    .aria_expanded(open)
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|style| {
                        style.shadow(vec![crate::primitives::focus_ring_shadow()])
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(content(0.04)))
                    .active(|style| style.bg(content(0.06)))
                    .child(
                        icon("chevron-right", 13.)
                            .flex_shrink_0()
                            .text_color(content(if open { 0.6 } else { 0.35 }))
                            .group_hover(group, |style| style.text_color(content(0.75)))
                            .with_transformation(Transformation::rotate(percentage(
                                rotation * 0.25,
                            ))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_agent_part(key.clone(), !open, anchor, cx);
                    }))
            }
            None => header.role(Role::Group),
        };
        let mut body = div().w_full().min_w_0().flex().flex_col().child(header);
        if let Some((key, _)) = &disclosure
            && self.agent_panels.part_visible(key, open)
        {
            // Under the words, past the mark.
            let mark = if marked {
                crate::tab_tile::ACTIVITY_TILE.w + 8.
            } else {
                0.
            };
            let inset = if on_surface { PAD + mark } else { mark };
            let width = tasks::panel_width(self, start);
            let inner = detail(self, cx);
            let detail = div()
                .w_full()
                .min_w_0()
                .pl(px(inset))
                .pr(px(if on_surface { PAD } else { 0. }))
                .pt(px(2.))
                .pb(px(10.))
                .child(
                    div()
                        .id((SharedString::from(format!("{kind}-detail")), start))
                        .debug_selector(move || format!("{kind}-detail-{start}"))
                        .w_full()
                        .min_w_0()
                        .max_h(px(DETAIL_MAX))
                        .overflow_y_scroll()
                        .child(inner.w_full().min_w_0().flex().flex_col().gap(px(10.))),
                );
            body = body.child(tasks::disclosure(
                self,
                key,
                open,
                width,
                detail.into_any_element(),
            ));
        }
        let Seat::Surface { first, last } = seat else {
            return body.into_any_element();
        };
        let edge = content(if is_light() { 0.09 } else { 0.07 });
        div()
            .debug_selector(move || format!("{kind}-surface-{start}"))
            .mx(px(-BLEED))
            .bg(content(if is_light() { 0.022 } else { 0.03 }))
            .border_color(edge)
            .border_x_1()
            // Neighbours share one surface, parted by a single hairline.
            .border_t_1()
            .when(first, |d| d.rounded_t(px(RADIUS)))
            .when(last, |d| d.rounded_b(px(RADIUS)).border_b_1())
            .child(body)
            .into_any_element()
    }

    /// Copies technical detail and lets its button say so for a moment.
    pub(super) fn copy_detail(&mut self, start: usize, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.copied_detail = Some(start);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1_500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_detail == Some(start) {
                    this.copied_detail = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn copy_button(
        &self,
        kind: &'static str,
        start: usize,
        label: &'static str,
        text: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copied = self.copied_detail == Some(start);
        div()
            .id((SharedString::from(format!("{kind}-copy")), start))
            .debug_selector(move || format!("{kind}-copy-{start}"))
            .role(Role::Button)
            .aria_label(if copied { "Copied" } else { label })
            .focusable()
            .tab_stop(true)
            .focus_visible(|style| style.shadow(vec![crate::primitives::focus_ring_shadow()]))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(22.))
            .px(px(7.))
            .ml(px(-7.))
            .rounded(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(content(0.55))
            .hover(|style| style.bg(content(0.06)).text_color(content(0.9)))
            .active(|style| style.bg(content(0.09)))
            .child(icon(if copied { "check" } else { "copy" }, 12.).flex_shrink_0())
            .child(if copied { "Copied" } else { label })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_detail(start, text.clone(), cx);
            }))
            .into_any_element()
    }
}
