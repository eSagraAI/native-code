//! Semantic cards for provider notices: OMP `<system-notice>` background
//! jobs and supervised-process updates, advisor notes and plain interjections.
//!
//! Background jobs read as premium process cards: a ringed state tile, the
//! human job title derived from the command, a compact job/time subtitle, the
//! shared semantic state chip, a copyable monospace command chip, key-line
//! previews, and a bounded, keyboard-accessible output disclosure. Consecutive
//! background jobs fold into one compact group card that keeps every job
//! individually accessible.
use super::{TranscriptView, tasks};
use crate::status::{self, State};
use crate::theme::*;
use gpui::{
    AnyElement, Context, Hsla, KeyDownEvent, MouseButton, Role, SharedString, Transformation, div,
    percentage, prelude::*, px,
};
use native_code_core::transcript::{Interjection, NoticeCard, NoticeKind, NoticeStatus};
use std::time::Duration;

/// Longest output shown expanded; older lines collapse into a counted notice.
const MAX_DETAIL_LINES: usize = 80;
/// Highlight colors tuned per theme for output lines.
fn fail_ink() -> Hsla {
    State::Failed.tone()
}
fn warn_ink() -> Hsla {
    State::Waiting.tone()
}

fn is_activate(event: &KeyDownEvent) -> bool {
    matches!(
        event.keystroke.key.to_ascii_lowercase().as_str(),
        "enter" | "space"
    )
}

fn semantic(status: NoticeStatus) -> State {
    State::from_notice(status)
}

/// The chip label: the semantic state, with exit code for failures and the
/// live clock for running jobs (`Running · 0:42`).
fn status_chip_label_parts(
    status: NoticeStatus,
    exit_code: Option<i32>,
    elapsed_ms: Option<u64>,
    base_label: &str,
) -> String {
    match status {
        NoticeStatus::Completed => "Completed".into(),
        NoticeStatus::Failed => match exit_code {
            Some(code) => format!("Failed · exit {code}"),
            None => "Failed".into(),
        },
        NoticeStatus::Running => match elapsed_ms {
            Some(ms) => format!("Running · {}", status::clock(ms)),
            None => "Running".into(),
        },
        NoticeStatus::Cancelled => "Cancelled".into(),
        _ => base_label.to_owned(),
    }
}

fn status_chip_label(card: &NoticeCard, elapsed_ms: Option<u64>) -> String {
    status_chip_label_parts(
        card.status,
        card.exit_code,
        elapsed_ms,
        card.status_label.as_str(),
    )
}

fn exit_badge(start: usize, code: i32, color: Hsla) -> gpui::Div {
    div()
        .debug_selector(move || format!("notice-exit-{start}"))
        .flex_shrink_0()
        .px(px(6.))
        .py(px(2.))
        .rounded(px(6.))
        .border_1()
        .border_color(color.opacity(0.24))
        .font_family(crate::fonts::mono())
        .text_size(px(10.5))
        .line_height(px(14.))
        .text_color(color)
        .child(format!("exit {code}"))
}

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

fn running_bar(start: usize, color: Hsla, reduced: bool) -> AnyElement {
    if reduced {
        return div()
            .debug_selector(move || format!("notice-progress-{start}"))
            .relative()
            .h(px(2.))
            .w_full()
            .overflow_hidden()
            .bg(content(0.05))
            .child(
                div()
                    .h(px(2.))
                    .w(gpui::relative(0.3))
                    .rounded_full()
                    .bg(color.opacity(0.4)),
            )
            .into_any_element();
    }
    crate::pulse::looping(
        ("notice-progress", start),
        Duration::from_millis(1_600),
        crate::pulse::Rate::Half,
        move |phase| {
            let width = 0.28;
            let x = (phase * (1. + width) - width).clamp(0., 1.);
            div()
                .debug_selector(move || format!("notice-progress-{start}"))
                .relative()
                .h(px(2.))
                .w_full()
                .overflow_hidden()
                .bg(content(0.05))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .h(px(2.))
                        .left(gpui::relative(x))
                        .w(gpui::relative(width))
                        .rounded_full()
                        .bg(color.opacity(0.55)),
                )
        },
    )
    .into_any_element()
}

/// Shared-clock clock for a running job; static under reduced motion.
fn elapsed_clock(start: usize, started_at: u64, reduced: bool) -> AnyElement {
    if reduced {
        let elapsed = native_code_core::time::now_ms().saturating_sub(started_at);
        return div()
            .debug_selector(move || format!("notice-clock-{start}"))
            .font_features(status::tabular())
            .child(status::clock(elapsed))
            .into_any_element();
    }
    crate::pulse::looping(
        ("notice-time", start),
        Duration::from_millis(1_000),
        crate::pulse::Rate::Low,
        move |_| {
            let elapsed = native_code_core::time::now_ms().saturating_sub(started_at);
            div()
                .debug_selector(move || format!("notice-clock-{start}"))
                .font_features(status::tabular())
                .child(status::clock(elapsed))
        },
    )
    .into_any_element()
}

/// Group header summary: `2 completed · 1 running`, in a stable order.
fn group_counts_label(states: &[State]) -> String {
    let count = |needle: State| states.iter().filter(|state| **state == needle).count();
    let mut parts = Vec::new();
    let completed = count(State::Completed);
    let failed = count(State::Failed);
    let running = count(State::Running);
    let cancelled = count(State::Cancelled);
    if completed > 0 {
        parts.push(format!("{completed} completed"));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    if running > 0 {
        parts.push(format!("{running} running"));
    }
    if cancelled > 0 {
        parts.push(format!("{cancelled} cancelled"));
    }
    parts.join(" · ")
}

fn group_overall(states: &[State]) -> State {
    if states.contains(&State::Running) {
        State::Running
    } else if states.contains(&State::Failed) {
        State::Failed
    } else if states.contains(&State::Cancelled) {
        State::Cancelled
    } else {
        State::Completed
    }
}

fn notice_toggle(
    key: String,
    open: bool,
    anchor_start: usize,
    start: usize,
    label: String,
    rotation: f32,
    cx: &mut Context<TranscriptView>,
) -> gpui::Stateful<gpui::Div> {
    let toggle_key = key.clone();
    let click_key = key.clone();
    div()
        .id(("notice-expand", start))
        .debug_selector(move || format!("notice-expand-{start}"))
        .role(Role::Button)
        .aria_expanded(open)
        .aria_label(label.clone())
        .focusable()
        .tab_stop(true)
        .focus(crate::primitives::focus_ring)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .py(px(7.))
        .border_t_1()
        .border_color(content(0.05))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(content(0.68))
        .hover(|s| s.bg(content(0.05)).text_color(content(0.95)))
        .child(
            icon("chevron-right", 12.)
                .text_color(content(0.58))
                .with_transformation(Transformation::rotate(percentage(rotation * 0.25))),
        )
        .child(label)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            if is_activate(event) {
                this.toggle_agent_part(toggle_key.clone(), !open, anchor_start, cx);
                cx.stop_propagation();
            }
        }))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_agent_part(click_key.clone(), !open, anchor_start, cx);
        }))
}

impl TranscriptView {
    pub(super) fn notice_card(
        &mut self,
        note: &Interjection,
        start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = note.card();
        let sent_at = self.source.get(start).and_then(|row| row.sent_at);
        let body = self.notice_body(&card, start, start, sent_at, false, cx);
        div()
            .w_full()
            .min_w_0()
            .py_1()
            .child(body)
            .into_any_element()
    }

    fn copy_notice_command(&mut self, start: usize, command: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(command));
        self.copied_notice = Some(start);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1_500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.copied_notice == Some(start) {
                    this.copied_notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn notice_body(
        &mut self,
        card: &NoticeCard,
        start: usize,
        anchor_start: usize,
        sent_at: Option<u64>,
        nested: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let structured = matches!(card.kind, NoticeKind::Job | NoticeKind::Process);
        let state = semantic(card.status);
        let color = status::tone(state);
        let reduced = cx.reduce_motion();
        let detail_lines_count = card.detail.lines().count();
        let detail_chars = card.detail.chars().count();
        let long_detail = detail_lines_count > 4 || detail_chars > 320;
        let command_multiline = card
            .command
            .as_ref()
            .is_some_and(|command| command.contains('\n'));
        let expandable = if structured {
            !card.detail.is_empty() || command_multiline
        } else {
            long_detail
        };
        let key = format!("notice:{start}");
        let open = self.agent_panels.part_open(&key, false);
        let expanded_visible = self.agent_panels.part_visible(&key, open);
        let raw_width = tasks::panel_width(self, anchor_start);
        let width = if nested {
            px((f32::from(raw_width) - 18.).max(1.))
        } else {
            raw_width
        };
        let running_start = (card.status == NoticeStatus::Running)
            .then_some(sent_at)
            .flatten();
        let elapsed_now = running_start
            .map(|started_at| native_code_core::time::now_ms().saturating_sub(started_at));
        let title = if structured {
            card.job_title.clone().unwrap_or_else(|| card.title.clone())
        } else {
            card.title.clone()
        };
        let chip_now = status_chip_label(card, elapsed_now);
        let aria = if structured {
            format!(
                "{}: {} · {}",
                title,
                card.subject.as_deref().unwrap_or(&card.title),
                chip_now
            )
        } else if card.summary.is_empty() {
            format!("{} · {}", card.title, card.status_label)
        } else {
            format!("{}: {} · {}", card.title, card.summary, card.status_label)
        };

        // Header: ringed state tile, human title, compact job/time subtitle and
        // the shared semantic chip (live clock while running).
        let ring_size = if nested { 26. } else { 32. };
        let tile = status::state_ring(("notice-ring", start), state, ring_size, reduced);

        let status = card.status;
        let exit_code = card.exit_code;
        let base_label = card.status_label.clone();
        let chip_inner: AnyElement =
            if status == NoticeStatus::Running && running_start.is_some() && !reduced {
                let started_at = running_start.unwrap_or_default();
                crate::pulse::looping(
                    ("notice-chip-timer", start),
                    Duration::from_millis(1_000),
                    crate::pulse::Rate::Low,
                    move |_| {
                        let elapsed = native_code_core::time::now_ms().saturating_sub(started_at);
                        status::chip_labeled(
                            ("notice-chip-dot", start),
                            state,
                            status_chip_label_parts(status, exit_code, Some(elapsed), &base_label),
                            false,
                        )
                    },
                )
                .into_any_element()
            } else {
                status::chip_labeled(
                    ("notice-chip-dot", start),
                    state,
                    status_chip_label(card, elapsed_now),
                    reduced,
                )
                .into_any_element()
            };
        let chip = div()
            .debug_selector(move || format!("notice-status-{start}"))
            .flex_shrink_0()
            .child(chip_inner);

        let mut title_row = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .child(
                div()
                    .debug_selector(move || format!("notice-title-{start}"))
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(if nested { 12.5 } else { 13.5 }))
                    .line_height(px(if nested { 17. } else { 18. }))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.95))
                    .child(title.clone()),
            )
            .child(chip);
        if card.command.is_none()
            && let Some(code) = card.exit_code
        {
            title_row = title_row.child(exit_badge(start, code, color));
        }

        let mut header_text = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(if nested { 4. } else { 5. }))
            .child(title_row);

        // Subtitle: job name plus the running/job time in tabular numerals.
        if structured {
            let mut subtitle = div()
                .debug_selector(move || format!("notice-subtitle-{start}"))
                .flex()
                .items_center()
                .gap(px(5.))
                .min_w_0()
                .text_size(px(11.5))
                .line_height(px(15.))
                .text_color(content(0.52));
            if let Some(subject) = &card.subject {
                subtitle = subtitle.child(div().min_w_0().truncate().child(subject.clone()));
            }
            if let Some(started_at) = running_start {
                subtitle =
                    subtitle.child(div().flex_shrink_0().text_color(content(0.34)).child("·"));
                subtitle = subtitle.child(
                    div()
                        .flex_shrink_0()
                        .text_color(content(0.56))
                        .child(elapsed_clock(start, started_at, reduced)),
                );
            }
            if card.subject.is_some() || running_start.is_some() {
                header_text = header_text.child(subtitle);
            }
            if card.detail.trim().is_empty() && !card.summary.is_empty() && !nested {
                header_text = header_text.child(
                    div()
                        .debug_selector(move || format!("notice-summary-{start}"))
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(content(0.68))
                        .child(card.summary.clone()),
                );
            }
        }

        // Hint and matched-output metadata keep their quiet inline rows.
        if let Some(hint) = card.hint.clone() {
            header_text = header_text.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .min_w_0()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(color.opacity(0.9))
                    .child(icon("alert-circle", 12.).text_color(color))
                    .child(div().min_w_0().truncate().child(hint)),
            );
        }
        if let Some(meta) = card.meta.clone() {
            header_text = header_text.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .min_w_0()
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(content(0.68))
                    .child(icon("search-01", 12.).text_color(content(0.55)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(format!("Matched /{meta}/")),
                    ),
            );
        }

        // Command chip: one quiet monospace line with hover copy and exit code.
        if let Some(command) = card.command.as_ref() {
            let first = command.lines().next().unwrap_or("").trim();
            if !first.is_empty() {
                let rest = command.lines().count().saturating_sub(1);
                let group = SharedString::from(format!("notice-command-{start}"));
                let copied = self.copied_notice == Some(start);
                let cmd_key = command.clone();
                let cmd_click = command.clone();
                let copy =
                    div()
                        .id(("notice-copy", start))
                        .debug_selector(move || format!("notice-copy-{start}"))
                        .role(Role::Button)
                        .aria_label(if copied { "Copied" } else { "Copy command" })
                        .focusable()
                        .tab_stop(true)
                        .focus(crate::primitives::focus_ring)
                        .cursor_pointer()
                        .flex_shrink_0()
                        .size(px(22.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(if copied { 1. } else { 0. })
                        .group_hover(group.clone(), |s| s.opacity(1.))
                        .hover(|s| s.bg(content(0.1)))
                        .child(
                            icon(if copied { "check" } else { "copy" }, 12.)
                                .text_color(if copied { color } else { content(0.65) }),
                        )
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                            if is_activate(event) {
                                this.copy_notice_command(start, cmd_key.clone(), cx);
                                cx.stop_propagation();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_notice_command(start, cmd_click.clone(), cx);
                        }));
                let command_row = div()
                    .debug_selector(move || format!("notice-command-preview-{start}"))
                    .group(group)
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .mt(px(1.))
                    .pl(px(9.))
                    .pr(px(4.))
                    .py(px(4.))
                    .rounded(px(8.))
                    .bg(content(0.045))
                    .border_1()
                    .border_color(content(0.07))
                    .child(icon("terminal", 12.).text_color(content(0.42)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family(crate::fonts::mono())
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.72))
                            .child(first.to_owned()),
                    )
                    .when(rest > 0, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(content(0.5))
                                .child(format!("+{rest} lines")),
                        )
                    })
                    .child(copy);
                let command_row = if let Some(code) = card.exit_code {
                    command_row.child(exit_badge(start, code, color))
                } else {
                    command_row
                };
                header_text = header_text.child(command_row);
            }
        }

        // Smart collapsed preview: key result lines, or the last running lines.
        if structured && !expanded_visible && !card.detail.trim().is_empty() {
            if card.status == NoticeStatus::Running {
                let lines: Vec<String> = card
                    .detail
                    .lines()
                    .rev()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .take(2)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                if !lines.is_empty() {
                    header_text = header_text.child(
                        div()
                            .debug_selector(move || format!("notice-running-preview-{start}"))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .min_w_0()
                            .mt(px(1.))
                            .children(lines.into_iter().map(|line| {
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(crate::fonts::mono())
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(content(0.55))
                                    .child(line)
                            })),
                    );
                }
            } else {
                let take = if nested { 1 } else { 2 };
                let lines: Vec<String> = card.highlights().into_iter().take(take).collect();
                if !lines.is_empty() {
                    header_text = header_text.child(
                        div()
                            .debug_selector(move || format!("notice-preview-{start}"))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .min_w_0()
                            .mt(px(1.))
                            .children(lines.into_iter().map(|line| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .min_w_0()
                                    .child(div().size(px(4.)).rounded_full().bg(content(0.28)))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(crate::fonts::mono())
                                            .text_size(px(11.))
                                            .line_height(px(16.))
                                            .text_color(content(0.66))
                                            .child(line),
                                    )
                            })),
                    );
                }
            }
        }

        let header = div()
            .flex()
            .items_start()
            .gap(px(if nested { 8. } else { 10. }))
            .px(px(if nested { 10. } else { 12. }))
            .py(px(if nested { 8. } else { 10. }))
            .child(tile)
            .child(header_text);

        let card_bg = if nested {
            content(if is_light() { 0.022 } else { 0.026 })
        } else {
            content(if is_light() { 0.028 } else { 0.035 })
        };
        let card_border = if nested {
            content(if is_light() { 0.075 } else { 0.07 })
        } else {
            content(if is_light() { 0.095 } else { 0.085 })
        };
        let mut card_el = div()
            .id(if nested {
                ("notice-job", start)
            } else {
                ("interjection", start)
            })
            .debug_selector(move || format!("notice-{start}"))
            .role(Role::Group)
            .aria_label(aria)
            .w_full()
            .min_w_0()
            .rounded(px(if nested { 10. } else { 12. }))
            .border_1()
            .border_color(card_border)
            .bg(card_bg)
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header);

        if structured && card.status == NoticeStatus::Running {
            card_el = card_el.child(running_bar(start, state.indicator(), reduced));
        }

        // Plain notes (advisor, custom notices) show their body directly.
        if !structured && !card.detail.is_empty() {
            let open_plain = !long_detail || self.expanded.contains(&start);
            card_el = card_el.child(
                div()
                    .debug_selector(move || format!("notice-body-{start}"))
                    .min_w_0()
                    .px(px(12.))
                    .pb(px(10.))
                    .pl(px(12. + ring_size + 10.))
                    .when(!open_plain, |d| d.max_h(px(58.)).overflow_hidden())
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(content(0.78))
                    .child(card.detail.clone()),
            );
            if long_detail {
                let toggle_start = start;
                card_el = card_el.child(
                    div()
                        .id(("interjection-expand", start))
                        .debug_selector(move || format!("notice-plain-expand-{start}"))
                        .role(Role::Button)
                        .aria_expanded(open_plain)
                        .aria_label(if open_plain { "Show less" } else { "Show more" })
                        .focusable()
                        .tab_stop(true)
                        .focus(crate::primitives::focus_ring)
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(12.))
                        .py(px(7.))
                        .border_t_1()
                        .border_color(content(0.05))
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(content(0.68))
                        .hover(|s| s.bg(content(0.05)).text_color(content(0.95)))
                        .child(
                            icon(
                                if open_plain {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                },
                                12.,
                            )
                            .text_color(content(0.58)),
                        )
                        .child(if open_plain { "Show less" } else { "Show more" })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                            if is_activate(event) {
                                this.toggle(toggle_start, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle(toggle_start, cx);
                        })),
                );
            }
        }

        // Expanded structured body: command (if multiline) and bounded output.
        if structured && expanded_visible {
            let mut body = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.))
                .px(px(if nested { 10. } else { 12. }))
                .pb(px(if nested { 8. } else { 10. }));
            if command_multiline && let Some(command) = card.command.clone() {
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(content(0.68))
                                .child("Command"),
                        )
                        .child(
                            div()
                                .debug_selector(move || format!("notice-command-{start}"))
                                .min_w_0()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(content(0.07))
                                .bg(content(0.045))
                                .px(px(10.))
                                .py(px(8.))
                                .font_family(crate::fonts::mono())
                                .text_size(px(12.))
                                .line_height(px(19.))
                                .text_color(content(0.76))
                                .child(command),
                        ),
                );
            }
            if !card.detail.is_empty() {
                let lines: Vec<&str> = card.detail.lines().collect();
                let total = lines.len();
                let truncated = total > MAX_DETAIL_LINES;
                let shown = &lines[total.saturating_sub(MAX_DETAIL_LINES)..];
                let failed = card.status == NoticeStatus::Failed;
                let max_h = if nested { 240. } else { 320. };
                let exit_code = card.exit_code;
                let mut label = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .min_w_0()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.68))
                    .child(if failed { "Error output" } else { "Output" })
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_color(content(0.55))
                            .child(format!(
                                "{total} {}",
                                if total == 1 { "line" } else { "lines" }
                            )),
                    );
                if truncated {
                    label = label.child(
                        div()
                            .debug_selector(move || format!("notice-truncated-{start}"))
                            .flex_shrink_0()
                            .font_weight(gpui::FontWeight::NORMAL)
                            .text_color(content(0.55))
                            .child(format!("· Showing last {MAX_DETAIL_LINES} lines")),
                    );
                }
                let output = div()
                    .id(("notice-output", start))
                    .debug_selector(move || format!("notice-detail-{start}"))
                    .min_w_0()
                    .max_h(px(max_h))
                    .overflow_y_scroll()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if failed {
                        color.opacity(0.2)
                    } else {
                        content(0.07)
                    })
                    .bg(content(0.045))
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .font_family(crate::fonts::mono())
                    .text_size(px(12.))
                    .line_height(px(19.))
                    .children(shown.iter().map(|raw| {
                        let line = raw.trim_end_matches('\r').trim_end();
                        let error = line_is_error(line, exit_code);
                        let warning = line_is_warning(line, exit_code);
                        let tone = if error {
                            fail_ink()
                        } else if warning {
                            warn_ink()
                        } else {
                            content(0.76)
                        };
                        div()
                            .w_full()
                            .min_w_0()
                            .rounded(px(3.))
                            .px(px(4.))
                            .mx(px(-4.))
                            .when(error, |d| d.bg(fail_ink().opacity(0.08)))
                            .when(warning, |d| d.bg(warn_ink().opacity(0.07)))
                            .text_color(tone)
                            .child(if line.is_empty() {
                                " ".to_owned()
                            } else {
                                line.to_owned()
                            })
                    }));
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(label)
                        .child(output),
                );
            }
            card_el = card_el.child(tasks::disclosure(
                self,
                &key,
                open,
                width,
                body.into_any_element(),
            ));
        }

        // Structured disclosures: keyboard-operable button with animated chevron.
        if structured && expandable {
            let label = if open {
                "Hide details".to_owned()
            } else if command_multiline && card.detail.is_empty() {
                "Show command".to_owned()
            } else {
                "Show details".to_owned()
            };
            let rotation = self.agent_panels.progress(&key, open).2;
            let toggle = notice_toggle(key.clone(), open, anchor_start, start, label, rotation, cx);
            card_el = card_el.child(toggle);
        }

        card_el.into_any_element()
    }

    /// A group of consecutive background-job cards: one compact header with
    /// counts and an expand/collapse-all toggle, then every job individually
    /// accessible with its own details disclosure.
    pub(super) fn notice_group_card(
        &mut self,
        anchor_start: usize,
        items: &[(usize, Interjection, Option<u64>)],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cards: Vec<(usize, NoticeCard, Option<u64>)> = items
            .iter()
            .map(|(start, note, sent_at)| (*start, note.card(), *sent_at))
            .collect();
        let states: Vec<State> = cards
            .iter()
            .map(|(_, card, _)| semantic(card.status))
            .collect();
        let overall = group_overall(&states);
        let counts = group_counts_label(&states);
        let count = cards.len();
        let title = format!(
            "{count} background job{}",
            if count == 1 { "" } else { "s" }
        );
        let reduced = cx.reduce_motion();
        let child_starts: Vec<usize> = cards.iter().map(|(start, _, _)| *start).collect();
        let all_open = child_starts.iter().all(|start| {
            self.agent_panels
                .part_open(&format!("notice:{start}"), false)
        });
        let toggle_label = if all_open {
            "Collapse all"
        } else {
            "Expand all"
        };
        let toggle_starts_click = child_starts.clone();
        let toggle_starts_key = child_starts.clone();
        let target_click = !all_open;
        let target_key = !all_open;
        let toggle = div()
            .id(("notice-group-toggle", anchor_start))
            .debug_selector(move || format!("notice-group-toggle-{anchor_start}"))
            .role(Role::Button)
            .aria_expanded(all_open)
            .aria_label(toggle_label)
            .focusable()
            .tab_stop(true)
            .focus(crate::primitives::focus_ring)
            .cursor_pointer()
            .flex_shrink_0()
            .h(px(24.))
            .px(px(8.))
            .rounded_full()
            .bg(content(0.05))
            .border_1()
            .border_color(content(0.08))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.))
            .line_height(px(15.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(content(0.68))
            .hover(|s| s.bg(content(0.1)).text_color(content(0.95)))
            .child(toggle_label)
            .child(icon(
                if all_open {
                    "chevron-up"
                } else {
                    "chevron-down"
                },
                11.,
            ))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if is_activate(event) {
                    let starts = toggle_starts_key.clone();
                    for start in starts {
                        let key = format!("notice:{start}");
                        if this.agent_panels.part_open(&key, false) != target_key {
                            this.toggle_agent_part(key, target_key, anchor_start, cx);
                        }
                    }
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| {
                let starts = toggle_starts_click.clone();
                for start in starts {
                    let key = format!("notice:{start}");
                    if this.agent_panels.part_open(&key, false) != target_click {
                        this.toggle_agent_part(key, target_click, anchor_start, cx);
                    }
                }
                cx.notify();
            }));

        let header = div()
            .debug_selector(move || format!("notice-group-header-{anchor_start}"))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .child(status::state_ring(
                ("notice-group-ring", anchor_start),
                overall,
                28.,
                reduced,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .debug_selector(move || format!("notice-group-title-{anchor_start}"))
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.95))
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("notice-group-counts-{anchor_start}"))
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.5))
                            .line_height(px(15.))
                            .text_color(content(0.58))
                            .child(counts.clone()),
                    ),
            )
            .child(toggle);

        let rows = div()
            .debug_selector(move || format!("notice-group-rows-{anchor_start}"))
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(8.))
            .pb(px(8.))
            .children(cards.into_iter().map(|(start, card, sent_at)| {
                self.notice_body(&card, start, anchor_start, sent_at, true, cx)
            }));

        div()
            .w_full()
            .min_w_0()
            .py_1()
            .child(
                div()
                    .id(("notice-group", anchor_start))
                    .debug_selector(move || format!("notice-group-{anchor_start}"))
                    .role(Role::Group)
                    .aria_label(format!("{title} · {counts}"))
                    .w_full()
                    .min_w_0()
                    .rounded(px(14.))
                    .border_1()
                    .border_color(content(if is_light() { 0.095 } else { 0.09 }))
                    .bg(content(if is_light() { 0.025 } else { 0.028 }))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(header)
                    .child(rows),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, TestAppContext, WindowBounds, WindowOptions, point, size};
    use native_code_core::transcript::Row;

    fn row(role: &str, text: impl Into<String>) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    fn note(custom_type: &str, text: &str) -> Row {
        let note = Interjection {
            text: text.into(),
            custom_type: custom_type.into(),
            severity: None,
        };
        row("interjection", serde_json::to_string(&note).unwrap())
    }

    fn render(window: gpui::WindowHandle<TranscriptView>, cx: &mut TestAppContext) {
        window.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
    }

    fn open_transcript(cx: &mut TestAppContext) -> gpui::WindowHandle<TranscriptView> {
        cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(900.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| TranscriptView::new()),
            )
            .unwrap()
        })
    }

    #[gpui::test]
    fn omp_notices_render_as_semantic_cards_and_expand_details(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = open_transcript(cx);
        let async_result = "<system-notice>\nBackground job cargo-check (cargo check -p native-code-core\ncargo test -p native-code-core transcript::notice) has completed.\nResume your work using the result below.\nrunning 6 tests\ntest one ... ok\ntest two ... ok\n\ntest result: ok. 2 passed; 0 failed\n\nexit=0\n</system-notice>";
        window
            .update(cx, |view, _, cx| {
                view.smooth_reveal = false;
                view.patch(
                    0,
                    vec![
                        row("user", "Check the build and launch the app"),
                        note("async-result", async_result),
                        note(
                            "launch-completion",
                            "Supervised process nc-app failed with exit code 255.",
                        ),
                        note("custom", "Plain note stays exactly as written."),
                        note(
                            "custom",
                            "A long plain note that clamps after four lines or 320 characters. Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur.",
                        ),
                    ],
                    cx,
                );
                view.work_folds.insert(1, true);
            })
            .unwrap();
        render(window, cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        // Structured cards hide their output until asked; plain notes stay visible.
        assert!(visual.debug_bounds("notice-1").is_some());
        assert!(visual.debug_bounds("notice-title-1").is_some());
        assert!(visual.debug_bounds("notice-command-preview-1").is_some());
        assert!(visual.debug_bounds("notice-copy-1").is_some());
        assert!(visual.debug_bounds("notice-status-1").is_some());
        assert!(visual.debug_bounds("notice-preview-1").is_some());
        assert!(visual.debug_bounds("notice-detail-1").is_none());
        assert!(visual.debug_bounds("notice-exit-2").is_some());
        assert!(visual.debug_bounds("notice-body-3").is_some());
        assert!(visual.debug_bounds("notice-expand-2").is_none());
        // Long plain notes have exactly one clamp toggle (no duplicate
        // "Show more" disclosure) and it expands the body in place.
        let plain_toggle = visual
            .debug_bounds("notice-plain-expand-4")
            .expect("plain note clamp toggle");
        assert!(visual.debug_bounds("notice-expand-4").is_none());
        let clamped = visual.debug_bounds("notice-body-4").expect("plain body");
        visual.simulate_click(plain_toggle.center(), Default::default());
        render(window, cx);
        let expanded = visual
            .debug_bounds("notice-body-4")
            .expect("expanded plain body");
        assert!(expanded.size.height > clamped.size.height);
        let plain_less = visual
            .debug_bounds("notice-plain-expand-4")
            .expect("plain note collapse toggle");
        visual.simulate_click(plain_less.center(), Default::default());
        render(window, cx);
        // Expanding the job reveals its multiline command and output.
        let expand = visual
            .debug_bounds("notice-expand-1")
            .expect("expand button");
        visual.simulate_click(expand.center(), Default::default());
        render(window, cx);
        let detail = visual
            .debug_bounds("notice-detail-1")
            .expect("output panel after expanding");
        let command = visual
            .debug_bounds("notice-command-1")
            .expect("multiline command after expanding");
        assert!(detail.size.height > px(20.));
        assert!(command.size.height >= px(20.));
        assert!(visual.debug_bounds("notice-summary-2").is_some());
        // Collapsing removes the animated body from layout.
        let collapse = visual.debug_bounds("notice-expand-1").expect("hide button");
        visual.simulate_click(collapse.center(), Default::default());
        render(window, cx);
        assert!(visual.debug_bounds("notice-detail-1").is_none());
    }

    #[gpui::test]
    fn consecutive_background_jobs_group_and_expand_all_or_one(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = open_transcript(cx);
        let ok = "<system-notice>\nBackground job cargo-check (cargo check -p app) has completed.\nResume your work using the result below.\n    Finished `dev` profile in 1.24s\n\nexit=0\n</system-notice>";
        let failed = "<system-notice>\nBackground job cargo-test (cargo test -p app) has completed.\nResume your work using the result below.\nerror[E0425]: cannot find value `x` in this scope\n\nexit=101\n</system-notice>";
        let running = "<system-notice>\nBackground job npm-run (npm run build) is still running. Its output matched /error|FAILED/:\nbuilding assets\n</system-notice>";
        window
            .update(cx, |view, _, cx| {
                view.smooth_reveal = false;
                view.patch(
                    0,
                    vec![
                        row("user", "Run the checks"),
                        note("async-result", ok),
                        note("async-result", failed),
                        note("async-notify", running),
                    ],
                    cx,
                );
            })
            .unwrap();
        render(window, cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        assert!(visual.debug_bounds("notice-group-1").is_some());
        assert!(visual.debug_bounds("notice-group-title-1").is_some());
        assert!(visual.debug_bounds("notice-group-counts-1").is_some());
        // Every job stays individually accessible inside the group card.
        for start in 1..=3 {
            assert!(
                visual
                    .debug_bounds(Box::leak(format!("notice-title-{start}").into_boxed_str()))
                    .is_some(),
                "job {start} title missing"
            );
            assert!(
                visual
                    .debug_bounds(Box::leak(format!("notice-{start}").into_boxed_str()))
                    .is_some(),
                "job {start} card missing"
            );
        }
        assert!(visual.debug_bounds("notice-detail-1").is_none());
        assert!(visual.debug_bounds("notice-detail-2").is_none());
        assert!(visual.debug_bounds("notice-detail-3").is_none());
        // One individual job expands without opening its siblings.
        let expand_two = visual
            .debug_bounds("notice-expand-2")
            .expect("job 2 disclosure");
        visual.simulate_click(expand_two.center(), Default::default());
        render(window, cx);
        assert!(visual.debug_bounds("notice-detail-2").is_some());
        assert!(visual.debug_bounds("notice-detail-1").is_none());
        assert!(visual.debug_bounds("notice-detail-3").is_none());
        // Expand all opens every job; collapse all closes them again.
        let expand_all = visual
            .debug_bounds("notice-group-toggle-1")
            .expect("group toggle");
        visual.simulate_click(expand_all.center(), Default::default());
        render(window, cx);
        for start in 1..=3 {
            assert!(
                visual
                    .debug_bounds(Box::leak(format!("notice-detail-{start}").into_boxed_str()))
                    .is_some(),
                "job {start} detail missing after expand all"
            );
        }
        let collapse_all = visual
            .debug_bounds("notice-group-toggle-1")
            .expect("group toggle");
        visual.simulate_click(collapse_all.center(), Default::default());
        render(window, cx);
        for start in 1..=3 {
            assert!(
                visual
                    .debug_bounds(Box::leak(format!("notice-detail-{start}").into_boxed_str()))
                    .is_none(),
                "job {start} detail stayed open after collapse all"
            );
        }
    }

    #[gpui::test]
    fn running_job_shows_static_timer_progress_bar_and_last_lines(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = open_transcript(cx);
        let raw = "<system-notice>\nBackground job npm-check-3 (npm run check) is still running. Its output matched /error|FAILED|test result/:\nline one\nlast visible line\n</system-notice>";
        let mut running = note("async-notify", raw);
        running.sent_at = Some(native_code_core::time::now_ms().saturating_sub(42_000));
        window
            .update(cx, |view, _, cx| {
                view.smooth_reveal = false;
                view.patch(0, vec![row("user", "Run checks"), running], cx);
            })
            .unwrap();
        render(window, cx);
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        assert!(visual.debug_bounds("notice-status-1").is_some());
        assert!(visual.debug_bounds("notice-subtitle-1").is_some());
        assert!(visual.debug_bounds("notice-clock-1").is_some());
        assert!(visual.debug_bounds("notice-progress-1").is_some());
        assert!(visual.debug_bounds("notice-running-preview-1").is_some());
        assert!(visual.debug_bounds("notice-preview-1").is_none());
    }

    #[test]
    fn status_chip_labels_follow_the_semantic_state_and_exit_code() {
        assert_eq!(
            status_chip_label_parts(NoticeStatus::Completed, Some(0), None, "Completed"),
            "Completed"
        );
        assert_eq!(
            status_chip_label_parts(NoticeStatus::Failed, Some(1), None, "Failed"),
            "Failed · exit 1"
        );
        assert_eq!(
            status_chip_label_parts(NoticeStatus::Failed, None, None, "Failed"),
            "Failed"
        );
        assert_eq!(
            status_chip_label_parts(NoticeStatus::Running, None, Some(42_000), "Running"),
            "Running · 0:42"
        );
        assert_eq!(
            status_chip_label_parts(NoticeStatus::Running, None, None, "Running"),
            "Running"
        );
        assert_eq!(
            status_chip_label_parts(NoticeStatus::Cancelled, None, None, "Stopped"),
            "Cancelled"
        );
        assert_eq!(
            status_chip_label_parts(NoticeStatus::Warning, None, None, "Concern"),
            "Concern"
        );
    }

    #[test]
    fn group_counts_and_overall_state_are_stable() {
        let states = [State::Completed, State::Completed, State::Running];
        assert_eq!(group_counts_label(&states), "2 completed · 1 running");
        assert_eq!(group_overall(&states), State::Running);
        let failed = [State::Completed, State::Failed, State::Cancelled];
        assert_eq!(
            group_counts_label(&failed),
            "1 completed · 1 failed · 1 cancelled"
        );
        assert_eq!(group_overall(&failed), State::Failed);
        assert_eq!(
            group_overall(&[State::Completed, State::Completed]),
            State::Completed
        );
        assert_eq!(group_counts_label(&[State::Cancelled]), "1 cancelled");
    }

    #[test]
    fn keyboard_activation_accepts_enter_and_space() {
        fn event(key: &str) -> KeyDownEvent {
            KeyDownEvent {
                keystroke: gpui::Keystroke {
                    modifiers: Default::default(),
                    key: key.into(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            }
        }
        assert!(is_activate(&event("enter")));
        assert!(is_activate(&event("space")));
        assert!(is_activate(&event("Enter")));
        assert!(!is_activate(&event("escape")));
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
                let ratio = contrast_over(status::tone(semantic(status)), background);
                assert!(
                    ratio >= 4.5,
                    "{theme} {status:?} contrast {ratio:.2} is below AA"
                );
            }
        }
    }
}
