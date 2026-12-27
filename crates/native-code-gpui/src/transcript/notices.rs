//! What a provider slips into the transcript: reports about background jobs
//! and supervised processes, and notes such as an advisor's.
//!
//! A job reads as one [`super::activity_row`] line in the same words as the
//! commands beside it, with its command and output behind the line. A note is
//! text someone wrote, so it stays readable in place.
use super::TranscriptView;
use super::activity_row::{field, pair, state_word, value};
use super::tasks;
use crate::status::{self, State};
use crate::theme::*;
use gpui::{
    AnyElement, Context, Div, Hsla, Role, SharedString, Transformation, div, percentage,
    prelude::*, px,
};
use native_code_core::provider::BackgroundTask;
use native_code_core::transcript::{Interjection, NoticeCard, NoticeStatus};

/// Longest output shown expanded; older lines collapse into a counted notice.
const MAX_DETAIL_LINES: usize = 80;

fn line_is_error(line: &str, exit_code: Option<i32>) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.starts_with("error")
        || lower.contains("error[")
        || lower.contains("panicked at")
        || lower.starts_with("fatal")
        || lower.starts_with("failures:")
        || lower == "failed"
        || lower.starts_with("failed ")
        || lower.ends_with(" failed")
        || lower.contains(": error")
        || lower.contains("syntaxerror")
        || lower.contains("cannot find")
        || lower.contains("not found")
        || lower.contains("exception")
        || (lower.starts_with("exit=") && exit_code.is_some_and(|code| code != 0))
}

fn line_is_warning(line: &str, exit_code: Option<i32>) -> bool {
    if line_is_error(line, exit_code) {
        return false;
    }
    let lower = line.trim().to_ascii_lowercase();
    lower.starts_with("warning") || lower.contains("warning:")
}

/// Who a job line is about and what became of it. A background search or read
/// says so; any other job goes by its name.
fn caption(card: &NoticeCard, superseded: bool, live: bool) -> (Option<String>, String) {
    let running = card.status == NoticeStatus::Running && !superseded;
    let plain = matches!(card.status, NoticeStatus::Completed | NoticeStatus::Running);
    if plain && !superseded && card.command.is_some() {
        let shown = card.as_call().presentation();
        let phrase = match shown.action.as_str() {
            "Find" | "Search" if running => format!("Searching for {}", shown.target),
            "Find" | "Search" => format!("Searched for {}", shown.target),
            "Read" if running => format!("Reading {}", shown.target),
            "Read" => format!("Read {}", shown.target),
            _ => String::new(),
        };
        if !phrase.is_empty() {
            return (None, phrase);
        }
    }
    let name = card
        .job_title
        .clone()
        .unwrap_or_else(|| "Background job".into());
    let phrase = match card.status {
        _ if superseded => "reported progress".to_owned(),
        NoticeStatus::Running if live => "is running".into(),
        NoticeStatus::Running => "was still running".into(),
        NoticeStatus::Completed => "finished".into(),
        NoticeStatus::Failed => match card.exit_code {
            Some(code) => format!("failed with exit code {code}"),
            None => "failed".into(),
        },
        NoticeStatus::Cancelled => "was stopped".into(),
        _ => "sent an update".into(),
    };
    (Some(name), phrase)
}

/// The line that explains a failure best: the first error the output has.
fn failure_note(card: &NoticeCard) -> Option<String> {
    let highlights = card.highlights();
    highlights
        .iter()
        .find(|line| line_is_error(line, card.exit_code))
        .cloned()
        .or_else(|| card.hint.clone())
        .or_else(|| highlights.into_iter().next())
}

/// Commands and output, on the one surface code has in a detail.
fn code_block(selector: String, failed: bool) -> Div {
    div()
        .debug_selector(move || selector.clone())
        .min_w_0()
        .rounded(px(8.))
        .border_1()
        .border_color(if failed {
            State::Failed.tone().opacity(0.2)
        } else {
            content(0.07)
        })
        .bg(content(0.04))
        .px(px(10.))
        .py(px(8.))
        .flex()
        .flex_col()
        .font_family(crate::fonts::mono())
        .text_size(px(12.))
        .line_height(px(19.))
        .text_color(content(0.76))
}

impl TranscriptView {
    /// A background job's report as a card of its own in the chat: status
    /// tile, what ran, its result preview and the full output behind a
    /// disclosure. Shared by threads and Bot chats.
    pub(super) fn job_row(
        &mut self,
        note: &Interjection,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = note.card();
        let live = self.streaming && start >= self.live_start;
        let state = match State::from_notice(card.status) {
            // Nobody watches the job once its turn is over.
            State::Running if !live => State::Waiting,
            State::Idle => State::Completed,
            state => state,
        };
        let (subject, phrase) = caption(&card, false, live);
        let failed = state == State::Failed;
        let reduced = cx.reduce_motion();
        let key = format!("notice:{start}");
        let open = self.agent_panels.part_open(&key, false);
        let rotation = self.agent_panels.progress(&key, open).2;
        let has_detail = card.command.is_some()
            || !card.detail.trim().is_empty()
            || card.meta.is_some()
            || failed;
        let headline = card
            .job_title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .or_else(|| subject.clone())
            .unwrap_or_else(|| card.title.clone());
        let subject = subject.filter(|name| name != &headline);
        let note_line = failed.then(|| failure_note(&card)).flatten();
        let command_line = card.command.as_deref().and_then(|command| {
            let first = command.lines().find(|line| !line.trim().is_empty())?;
            let mut text: String = first.trim().chars().take(140).collect();
            if first.trim().chars().count() > 140 {
                text.push('…');
            }
            Some(text)
        });
        let state_label = match state {
            State::Running => "Running",
            State::Waiting => "Waiting",
            State::Completed => "Completed",
            State::Failed => "Failed",
            State::Cancelled => "Stopped",
            State::NeedsYou => "Needs you",
            State::Idle => "Done",
        };
        let word = state_word(state);
        let chip = status::chip_labeled(
            SharedString::from(format!("job-chip-dot-{start}")),
            state,
            state_label,
            reduced,
        )
        .debug_selector(move || format!("job-state-{start}-{word}"));
        let click_key = key.clone();
        let header = div()
            .id(("job-row", start))
            .debug_selector(move || format!("job-row-{start}"))
            .role(Role::Button)
            .aria_label(format!(
                "{headline}: {phrase}. {}",
                if open { "Hide details" } else { "Show details" }
            ))
            .aria_expanded(open)
            .group("job-card")
            .flex()
            .items_center()
            .gap(px(11.))
            .min_w(px(0.))
            .px(px(12.))
            .py(px(10.))
            .when(has_detail, |d| {
                d.focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .focus_visible(|style| {
                        style.shadow(vec![crate::primitives::focus_ring_shadow()])
                    })
                    .hover(|style| style.bg(content(0.025)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_agent_part(click_key.clone(), !open, start, cx);
                    }))
            })
            .child(
                div()
                    .debug_selector(move || format!("job-ring-{start}"))
                    .child(status::state_ring(
                        SharedString::from(format!("job-ring-loop-{start}")),
                        state,
                        30.,
                        reduced,
                    )),
            )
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
                            .min_w(px(0.))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.))
                                    .line_height(px(13.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(0.42))
                                    .child("BACKGROUND JOB"),
                            )
                            .when_some(card.exit_code, |d, code| {
                                d.child(crate::interaction_ui::pill(
                                    format!("exit {code}"),
                                    if code == 0 {
                                        State::Completed.tone()
                                    } else {
                                        State::Failed.tone()
                                    },
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(6.))
                            .min_w(px(0.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.5))
                                    .line_height(px(19.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(0.95))
                                    .child(headline),
                            )
                            .when_some(subject, |d, subject| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.5))
                                        .text_color(content(0.42))
                                        .child(subject),
                                )
                            }),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("job-phrase-{start}"))
                            .min_w(px(0.))
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(if failed {
                                State::Failed.tone()
                            } else {
                                content(0.58)
                            })
                            .child(phrase),
                    )
                    .when_some(command_line, |d, command| {
                        d.child(
                            div()
                                .min_w(px(0.))
                                .truncate()
                                .font_family(crate::fonts::mono())
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(content(0.44))
                                .child(format!("$ {command}")),
                        )
                    }),
            )
            .child(chip)
            .when(has_detail, |d| {
                d.child(
                    icon("chevron-right", 13.)
                        .flex_shrink_0()
                        .text_color(content(if open { 0.65 } else { 0.35 }))
                        .group_hover("job-card", |style| style.text_color(content(0.8)))
                        .with_transformation(Transformation::rotate(percentage(rotation * 0.25))),
                )
            });
        let mut surface = div()
            .id(("job-surface", start))
            .debug_selector(move || format!("job-surface-{start}"))
            .relative()
            .my(px(4.))
            .w_full()
            .min_w_0()
            .rounded(px(14.))
            .border_1()
            .border_color(if failed {
                State::Failed.tone().opacity(0.26)
            } else {
                content(if crate::theme::is_light() {
                    0.09
                } else {
                    0.085
                })
            })
            .bg(content(if crate::theme::is_light() {
                0.022
            } else {
                0.028
            }))
            .shadow(vec![gpui::BoxShadow {
                color: gpui::hsla(
                    0.,
                    0.,
                    0.,
                    if crate::theme::is_light() { 0.07 } else { 0.2 },
                ),
                offset: gpui::point(px(0.), px(4.)),
                blur_radius: px(14.),
                spread_radius: px(-6.),
                inset: false,
            }])
            .child(header);
        if let Some(note) = note_line {
            surface = surface.child(
                div()
                    .debug_selector(move || format!("job-note-{start}"))
                    .px(px(12.))
                    .pb(px(10.))
                    .pl(px(53.))
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(State::Failed.tone())
                    .child(icon("alert-circle", 12.).flex_shrink_0().mt(px(2.)))
                    .child(div().min_w(px(0.)).flex_1().child(note)),
            );
        }
        if has_detail && self.agent_panels.part_visible(&key, open) {
            let width = tasks::panel_width(self, start);
            let inner = self.job_detail(&card, start, cx);
            let detail = div()
                .id(("job-detail", start))
                .debug_selector(move || format!("job-detail-{start}"))
                .w_full()
                .min_w(px(0.))
                .max_h(px(260.))
                .overflow_y_scroll()
                .px(px(12.))
                .pb(px(12.))
                .pl(px(53.))
                .child(inner.w_full().min_w(px(0.)).flex().flex_col().gap(px(10.)));
            surface = surface.child(tasks::disclosure(
                self,
                &key,
                open,
                width,
                detail.into_any_element(),
            ));
        }
        surface.into_any_element()
    }

    /// A live background task the provider yielded: shown as a running card
    /// at the tail of every chat until its result notification arrives.
    pub(super) fn running_job_row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(task) = self.running_jobs.get(index).cloned() else {
            return div().into_any_element();
        };
        let reduced = cx.reduce_motion();
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN))
                    .min_w(px(0.))
                    .px(px(COLUMN_PAD))
                    .py(px(4.))
                    .child(running_job_card(&task, reduced)),
            )
            .into_any_element()
    }

    fn job_detail(&mut self, card: &NoticeCard, start: usize, cx: &mut Context<Self>) -> Div {
        let failed = card.status == NoticeStatus::Failed;
        let mut body = div();
        if let Some(command) = &card.command {
            body = body.child(field(
                format!("job-command-{start}"),
                "Command",
                code_block(format!("job-command-text-{start}"), false)
                    .child(command.clone())
                    .into_any_element(),
            ));
        }
        if let Some(pattern) = &card.meta {
            body = body.child(pair(
                format!("job-matched-{start}"),
                "Matched",
                value(pattern.clone(), content(0.72)),
            ));
        }
        if !card.detail.trim().is_empty() {
            let lines: Vec<&str> = card.detail.lines().collect();
            let total = lines.len();
            let shown = &lines[total.saturating_sub(MAX_DETAIL_LINES)..];
            let line = |raw: &&str| {
                let line = raw.trim_end();
                let ink: Option<Hsla> = if line_is_error(line, card.exit_code) {
                    Some(status::tone(State::Failed))
                } else if line_is_warning(line, card.exit_code) {
                    Some(status::tone(State::Waiting))
                } else {
                    None
                };
                div()
                    .min_w_0()
                    .when_some(ink, |d, ink| d.text_color(ink))
                    .child(if line.is_empty() { " " } else { line }.to_owned())
            };
            body = body.child(field(
                format!("job-output-{start}"),
                "Output",
                code_block(format!("job-output-text-{start}"), failed)
                    .when(total > MAX_DETAIL_LINES, |d| {
                        d.child(
                            div()
                                .text_color(content(0.45))
                                .child(format!("Last {MAX_DETAIL_LINES} of {total} lines")),
                        )
                    })
                    .children(shown.iter().map(line))
                    .into_any_element(),
            ));
        }
        if let Some(hint) = card.hint.clone().filter(|_| failed) {
            body = body.child(value(hint, content(0.6)));
        }
        let text = [card.command.as_deref(), Some(card.detail.as_str())]
            .into_iter()
            .flatten()
            .filter(|part| !part.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        body.child(
            div()
                .flex()
                .child(self.copy_button("job", start, "Copy details", text, cx)),
        )
    }

    /// A note written by someone: an advisor, a reminder, a plain message.
    pub(super) fn note_card(
        &mut self,
        note: &Interjection,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = note.card();
        let state = State::from_notice(card.status);
        let long = card.detail.lines().count() > 4 || card.detail.chars().count() > 320;
        let open = !long || self.expanded.contains(&start);
        // Only a concern or a blocker needs its weight spelled out.
        let weight = matches!(card.status, NoticeStatus::Failed | NoticeStatus::Warning)
            .then(|| card.status_label.clone());
        let aria = match &weight {
            Some(weight) => format!("{}: {weight}", card.title),
            None => card.title.clone(),
        };
        div()
            .id(("note", start))
            .debug_selector(move || format!("note-{start}"))
            .role(Role::Group)
            .aria_label(aria)
            .my(px(4.))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .pl(px(12.))
            .border_l_2()
            .border_color(if weight.is_some() {
                state.indicator()
            } else {
                content(0.14)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .child(
                        div()
                            .debug_selector(move || format!("note-title-{start}"))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.8))
                            .child(card.title.clone()),
                    )
                    .when_some(weight, |d, weight| {
                        d.child(div().text_color(state.tone()).child(weight))
                    }),
            )
            .child(
                div()
                    .debug_selector(move || format!("note-body-{start}"))
                    .min_w_0()
                    .when(!open, |d| d.max_h(px(60.)).overflow_hidden())
                    .text_size(px(13.5))
                    .line_height(px(20.))
                    .text_color(content(0.78))
                    .child(card.detail.clone()),
            )
            .when(long, |d| {
                let label = if open { "Show less" } else { "Show more" };
                d.child(
                    div().flex().child(
                        div()
                            .id(("note-expand", start))
                            .debug_selector(move || format!("note-expand-{start}"))
                            .role(Role::Button)
                            .aria_expanded(open)
                            .aria_label(label)
                            .focusable()
                            .tab_stop(true)
                            .focus_visible(|style| {
                                style.shadow(vec![crate::primitives::focus_ring_shadow()])
                            })
                            .cursor_pointer()
                            .px(px(6.))
                            .ml(px(-6.))
                            .rounded(px(6.))
                            .text_size(px(12.5))
                            .line_height(px(20.))
                            .text_color(content(0.55))
                            .hover(|style| style.bg(content(0.06)).text_color(content(0.9)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(start, cx))),
                    ),
                )
            })
            .into_any_element()
    }
}

/// A running background task as a live card: state spinner, what it is,
/// its command and a ticking clock on the shared pulse. Holds still under
/// reduced motion while keeping the real elapsed time.
fn running_job_card(task: &BackgroundTask, reduced: bool) -> AnyElement {
    use crate::pulse::{self, Rate};
    use std::time::Duration;
    let state = State::Running;
    let started_at = task.started_at;
    let id = task.id.clone();
    let clock_id = id.clone();
    let clock: AnyElement = if reduced {
        div()
            .debug_selector({
                let id = clock_id.clone();
                move || format!("running-job-clock-{id}")
            })
            .text_size(px(11.))
            .font_features(status::tabular())
            .text_color(content(0.46))
            .child(status::clock(
                native_code_core::time::now_ms().saturating_sub(started_at),
            ))
            .into_any_element()
    } else {
        pulse::looping(
            SharedString::from(format!("running-job-clock-loop-{clock_id}")),
            Duration::from_millis(1_000),
            Rate::Low,
            move |_| {
                div()
                    .debug_selector({
                        let id = clock_id.clone();
                        move || format!("running-job-clock-{id}")
                    })
                    .text_size(px(11.))
                    .font_features(status::tabular())
                    .text_color(content(0.46))
                    .child(status::clock(
                        native_code_core::time::now_ms().saturating_sub(started_at),
                    ))
            },
        )
        .into_any_element()
    };
    let spinner: AnyElement = if reduced {
        status::state_icon(state, 14.).into_any_element()
    } else {
        div()
            .size(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .child(crate::session_mark::spinner(
                SharedString::from(format!("running-job-spin-{id}")),
                Rate::Half,
            ))
            .into_any_element()
    };
    let sweep_id = id.clone();
    let sweep: AnyElement = if reduced {
        div()
            .absolute()
            .top_0()
            .left_0()
            .h_full()
            .w_full()
            .bg(picked_accent().opacity(0.35))
            .into_any_element()
    } else {
        pulse::looping(
            SharedString::from(format!("running-job-sweep-{sweep_id}")),
            Duration::from_millis(1_800),
            Rate::Half,
            move |phase| {
                // A soft band travels left to right along the edge.
                let position = (phase.fract() * 1.4 - 0.2) * 100.;
                div()
                    .absolute()
                    .top_0()
                    .left(gpui::relative(position / 100.))
                    .h_full()
                    .w(px(140.))
                    .bg(gpui::linear_gradient(
                        90.,
                        gpui::linear_color_stop(picked_accent().opacity(0.), 0.),
                        gpui::linear_color_stop(picked_accent().opacity(0.55), 1.),
                    ))
            },
        )
        .into_any_element()
    };
    let command_line = task.command.as_deref().and_then(|command| {
        let first = command.lines().find(|line| !line.trim().is_empty())?;
        let mut text: String = first.trim().chars().take(140).collect();
        if first.trim().chars().count() > 140 {
            text.push('…');
        }
        Some(text)
    });
    let glyph = if task.agent { "bot" } else { "terminal" };
    div()
        .id(SharedString::from(format!("running-job-{id}")))
        .debug_selector({
            let id = id.clone();
            move || format!("running-job-card-{id}")
        })
        .role(Role::Group)
        .aria_label(format!("Background job running: {}", task.description))
        .relative()
        .w_full()
        .min_w(px(0.))
        .overflow_hidden()
        .rounded(px(14.))
        .border_1()
        .border_color(content(if crate::theme::is_light() { 0.1 } else { 0.09 }))
        .bg(content(if crate::theme::is_light() {
            0.022
        } else {
            0.028
        }))
        .shadow(vec![gpui::BoxShadow {
            color: gpui::hsla(
                0.,
                0.,
                0.,
                if crate::theme::is_light() { 0.07 } else { 0.2 },
            ),
            offset: gpui::point(px(0.), px(4.)),
            blur_radius: px(14.),
            spread_radius: px(-6.),
            inset: false,
        }])
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(11.))
                .min_w(px(0.))
                .px(px(12.))
                .py(px(10.))
                .child(
                    div()
                        .debug_selector({
                            let id = id.clone();
                            move || format!("running-job-state-{id}-running")
                        })
                        .size(px(30.))
                        .flex_shrink_0()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.04))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .size(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(spinner)
                                .child(icon(glyph, 12.).text_color(content(0.5))),
                        ),
                )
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
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(content(0.42))
                                        .child("BACKGROUND JOB"),
                                )
                                .child(crate::interaction_ui::pill("Running", state.tone())),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.5))
                                .line_height(px(19.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child(task.description.clone()),
                        )
                        .when_some(command_line, |d, command| {
                            d.child(
                                div()
                                    .debug_selector({
                                        let id = id.clone();
                                        move || format!("running-job-command-{id}")
                                    })
                                    .truncate()
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(content(0.44))
                                    .child(format!("$ {command}")),
                            )
                        }),
                )
                .child(clock),
        )
        .child(
            div()
                .relative()
                .h(px(2.))
                .w_full()
                .overflow_hidden()
                .bg(content(0.05))
                .child(sweep),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(text: &str) -> NoticeCard {
        Interjection {
            text: format!("<system-notice>\n{text}\n</system-notice>"),
            custom_type: "async-result".into(),
            severity: None,
        }
        .card()
    }

    #[test]
    fn a_job_reads_as_what_it_did() {
        let result = |command: &str, code: i32| {
            format!(
                "Background job grep-1 ({command}) has completed.\nResume your work using the result below.\nsrc/a.rs:1\n\nexit={code}"
            )
        };
        assert_eq!(
            caption(
                &card(&result("grep -rn connector_card src", 0)),
                false,
                false
            ),
            (None, "Searched for connector_card".into())
        );
        let failed = card(&result("grep -rn connector_card src", 2));
        assert_eq!(caption(&failed, false, false).1, "failed with exit code 2");
        assert_eq!(caption(&failed, true, false).1, "reported progress");
    }

    #[test]
    fn a_failure_is_explained_by_its_first_error() {
        let failed = card(
            "Background job cargo-test (cargo test) has completed.\nResume your work using the result below.\n   Compiling app\nerror[E0425]: cannot find value `x`\n\nexit=101",
        );
        assert_eq!(
            failure_note(&failed).as_deref(),
            Some("error[E0425]: cannot find value `x`")
        );
    }

    fn luminance(color: Hsla) -> f32 {
        let rgba = color.to_rgb();
        let linear = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(rgba.r) + 0.7152 * linear(rgba.g) + 0.0722 * linear(rgba.b)
    }

    fn contrast_over(foreground: Hsla, background: Hsla) -> f32 {
        let fg = foreground.to_rgb();
        let bg = background.to_rgb();
        let alpha = fg.a.clamp(0., 1.);
        let mixed: Hsla = gpui::Rgba {
            r: fg.r * alpha + bg.r * (1. - alpha),
            g: fg.g * alpha + bg.g * (1. - alpha),
            b: fg.b * alpha + bg.b * (1. - alpha),
            a: 1.,
        }
        .into();
        let (a, b) = (luminance(mixed), luminance(background));
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn notice_status_tones_meet_wcag_aa_in_dark_and_light_themes() {
        for theme in ["dark", "light"] {
            let preferences = crate::settings::Preferences {
                theme: theme.into(),
                ..Default::default()
            };
            crate::theme::configure(&preferences, false);
            let background = background_base();
            for status in [
                NoticeStatus::Completed,
                NoticeStatus::Failed,
                NoticeStatus::Running,
                NoticeStatus::Cancelled,
                NoticeStatus::Warning,
                NoticeStatus::Info,
            ] {
                let ratio = contrast_over(status::tone(State::from_notice(status)), background);
                assert!(
                    ratio >= 4.5,
                    "{theme} {status:?} contrast {ratio:.2} is below AA"
                );
            }
        }
    }
}
