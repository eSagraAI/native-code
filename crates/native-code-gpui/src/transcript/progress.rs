//! A Bot's progress notes: discrete bubbles while its turn runs, folded into
//! "N updates" once it settles.
//!
//! Notes are `mono-card` rows of type `progress` (see `mono::proactivity`), so
//! they persist and reload with the chat. One list row per turn group holds
//! them all; it sits where the first note was posted.
use super::TranscriptView;
use crate::theme::*;
use gpui::{AnyElement, Context, Role, SharedString, div, prelude::*, px};
use native_code_core::mono::proactivity;
use native_code_core::transcript::Row;
use std::time::Instant;

pub(super) fn is_note(row: &Row) -> bool {
    proactivity::note_text(row).is_some()
}

impl TranscriptView {
    /// The notes of the turn group at `turn`, in order, each with its source
    /// row. Completion runs that continue the group count as part of it.
    pub(super) fn progress_notes(&self, turn: usize) -> Vec<(usize, String)> {
        let mut notes = Vec::new();
        let mut at = turn;
        while at < self.source.len() {
            if self.source[at].is_prompt() {
                let Some(next) = (at..self.source.len()).find(|&i| !self.source[i].is_prompt())
                else {
                    break;
                };
                if self.mono_group_start(next) != turn {
                    break;
                }
                at = next;
            }
            if let Some(text) = proactivity::note_text(&self.source[at]) {
                notes.push((at, text));
            }
            at += 1;
        }
        notes
    }

    pub(super) fn toggle_progress(&mut self, turn: usize, cx: &mut Context<Self>) {
        if !self.progress_open.remove(&turn) {
            self.progress_open.insert(turn);
        }
        self.list.pause_following_tail();
        let from = self
            .prompt_start(turn)
            .min(self.source.len().saturating_sub(1));
        self.rebuild(from, cx);
    }

    pub(super) fn progress_row(&mut self, turn: usize, cx: &mut Context<Self>) -> AnyElement {
        let notes = self.progress_notes(turn);
        // A running turn shows each note as it lands.
        let foldable = notes.len() > 1 && !self.activity_live(turn);
        let open = !foldable || self.progress_open.contains(&turn);
        let reduced = cx.reduce_motion();
        let now = Instant::now();
        let mut column = div()
            .debug_selector(move || format!("mono-progress-{turn}"))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(4.))
            .w_full()
            .min_w_0();
        if foldable {
            let label = format!("{} updates", notes.len());
            column = column.child(
                div()
                    .id(("mono-progress-toggle", turn))
                    .debug_selector(move || format!("mono-progress-toggle-{turn}"))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_expanded(open)
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.45))
                    .hover(|s| s.text_color(content(0.75)))
                    .child(SharedString::from(label))
                    .child(
                        icon(
                            if open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            12.,
                        )
                        .text_color(content(0.35))
                        .flex_shrink_0(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_progress(turn, cx))),
            );
        }
        if !open {
            return column.into_any_element();
        }
        for (k, (at, text)) in notes.into_iter().enumerate() {
            // A note that just arrived rises into place, like a message.
            let entrance = self.entrances.get(&at).filter(|_| !reduced).map(|born| {
                crate::reveal::bezier(
                    (now.duration_since(*born).as_secs_f32() / 0.28).min(1.),
                    0.22,
                    1.,
                    0.36,
                    1.,
                )
            });
            column = column.child(
                div()
                    .id(("mono-progress-note", at))
                    .debug_selector(move || format!("mono-progress-note-{turn}-{k}"))
                    .role(Role::Label)
                    .aria_label(format!("Progress: {text}"))
                    .max_w(px(520.))
                    .min_w_0()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(10.))
                    .bg(content(0.045))
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .text_color(content(0.62))
                    .when_some(entrance, |d, t| {
                        d.relative().top(px(8. * (1. - t))).opacity(t)
                    })
                    .child(SharedString::from(text)),
            );
        }
        column.into_any_element()
    }
}
