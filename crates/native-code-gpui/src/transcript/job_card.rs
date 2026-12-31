//! The card of a background job, one shape from start to finish: a tile with
//! the kind of work and its state, what ran, what came of it and how long it
//! took, with the whole command and output behind a disclosure.
use super::activity_row::{field, state_word, value};
use super::notices::{caption, code_block, failure_note, line_is_error, line_is_warning};
use super::{DelegationCardState, TranscriptView, dates, tasks};
use crate::pulse::{self, Rate};
use crate::status::{self, State};
use crate::theme::*;
use gpui::{
    AnyElement, BoxShadow, Context, Div, FontWeight, Hsla, Role, SharedString, Stateful,
    Transformation, div, percentage, point, prelude::*, px, relative,
};
use native_code_core::provider::BackgroundTask;
use native_code_core::transcript::{
    Interjection, JobLaunch, NoticeCard, NoticeKind, NoticeStatus, readable_command,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Longest output shown expanded; older lines collapse into a counted notice.
const MAX_DETAIL_LINES: usize = 80;
const RADIUS: f32 = 14.;
const TILE: f32 = 34.;

/// Where a job came from: the call that launched it and when.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct JobOrigin {
    launch: Arc<JobLaunch>,
    started_at: Option<u64>,
    /// From launch to this report. Unknown for rows saved without a time.
    took: Option<u64>,
}

/// The kind of work a job does: its glyph and its name.
fn kind(
    title: &str,
    command: Option<&str>,
    language: Option<&str>,
    process: bool,
) -> (&'static str, &'static str) {
    match language.map(str::to_ascii_lowercase).as_deref() {
        Some("js" | "javascript" | "ts" | "typescript") => return ("code", "JavaScript"),
        Some("py" | "python") => return ("code", "Python"),
        Some(_) => return ("code", "Script"),
        None => {}
    }
    if process {
        return ("zap", "Process");
    }
    let title = title.to_ascii_lowercase();
    let words: Vec<&str> = title
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .collect();
    let has = |names: &[&str]| words.iter().any(|word| names.contains(word));
    if has(&["test", "tests", "pytest", "nextest", "vitest", "jest"]) {
        ("test-tube", "Tests")
    } else if has(&["check", "clippy", "lint", "fmt", "tsc"]) {
        ("hammer", "Checks")
    } else if has(&["build", "compile", "rustc", "make"]) {
        ("hammer", "Build")
    } else if words.first() == Some(&"git") {
        ("git-branch", "Git")
    } else if matches!(words.first(), Some(&"searched" | &"searching")) {
        ("search", "Search")
    } else if words.first() == Some(&"eval") && command.is_none() {
        ("code", "Script")
    } else {
        ("terminal", "Shell")
    }
}

/// The raised surface every job and launched thread card sits on.
pub(crate) fn surface(tone: Option<Hsla>) -> Div {
    let light = is_light();
    div()
        .relative()
        .w_full()
        .min_w_0()
        .rounded(px(RADIUS))
        .border_1()
        .border_color(
            tone.map_or(content(if light { 0.1 } else { 0.09 }), |tone| {
                tone.opacity(if light { 0.26 } else { 0.3 })
            }),
        )
        .bg(if light {
            chat_surface()
        } else {
            content(0.032)
        })
        .shadow(vec![
            BoxShadow {
                color: black(if light { 0.05 } else { 0.16 }),
                offset: point(px(0.), px(1.)),
                blur_radius: px(2.),
                spread_radius: px(0.),
                inset: false,
            },
            BoxShadow {
                color: black(if light { 0.07 } else { 0.18 }),
                offset: point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(-6.),
                inset: false,
            },
        ])
        .overflow_hidden()
}

/// The chat's own colour without its glass, to cut a badge out of a tile.
fn ground() -> Hsla {
    Hsla {
        a: 1.,
        ..pane_fill()
    }
}

/// The state on the corner of a tile: a breathing dot while work goes on, a
/// solid mark once it is over.
pub(crate) fn badge(id: SharedString, state: State, reduced: bool) -> Div {
    let glyph = match state {
        State::Completed => Some("check"),
        State::Failed => Some("close"),
        State::Cancelled => Some("minus"),
        _ => None,
    };
    let base = div()
        .absolute()
        .bottom(px(-3.))
        .right(px(-3.))
        .size(px(15.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(ground());
    match glyph {
        Some(glyph) => base.child(
            div()
                .size(px(12.))
                .rounded_full()
                .bg(state.tone())
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, 8.).text_color(ground())),
        ),
        None => base.child(status::dot(id, state, reduced, 6.)),
    }
}

fn tile(id: SharedString, glyph: &'static str, state: State, reduced: bool) -> Div {
    let failed = state == State::Failed;
    let tone = state.tone();
    div()
        .relative()
        .flex_shrink_0()
        .size(px(TILE))
        .child(
            div()
                .size_full()
                .rounded(px(10.))
                .border_1()
                .border_color(if failed {
                    tone.opacity(0.28)
                } else {
                    content(0.1)
                })
                .bg(if failed {
                    tone.opacity(if is_light() { 0.06 } else { 0.1 })
                } else {
                    content(0.055)
                })
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, 16.).text_color(if failed { tone } else { content(0.8) })),
        )
        .child(badge(id, state, reduced))
}

/// Everything a card says before it is opened.
struct Heading {
    tile: AnyElement,
    title: SharedString,
    kind: &'static str,
    line: AnyElement,
    time: Option<AnyElement>,
    state: AnyElement,
    /// `Some(turn)` for a card that opens: how far its chevron has turned.
    chevron: Option<f32>,
}

fn heading(id: SharedString, parts: Heading) -> Stateful<Div> {
    div()
        .id(id)
        .group("job-card")
        .rounded(px(RADIUS - 1.))
        .flex()
        .items_center()
        .gap(px(12.))
        .min_w_0()
        .px(px(12.))
        .py(px(11.))
        .child(parts.tile)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.5))
                                .line_height(px(19.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child(parts.title),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.55))
                                .child(parts.kind),
                        ),
                )
                .child(parts.line),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(10.))
                .children(parts.time)
                .child(parts.state)
                .when_some(parts.chevron, |d, turn| {
                    d.child(
                        icon("chevron-right", 13.)
                            .flex_shrink_0()
                            .text_color(content(0.4))
                            .group_hover("job-card", |style| style.text_color(content(0.85)))
                            .with_transformation(Transformation::rotate(percentage(turn * 0.25))),
                    )
                }),
        )
}

/// Makes a card's heading open and close its detail.
fn opens(
    heading: Stateful<Div>,
    label: String,
    open: bool,
    key: String,
    start: usize,
    cx: &mut Context<TranscriptView>,
) -> Stateful<Div> {
    heading
        .role(Role::Button)
        .aria_label(format!(
            "{label}. {}",
            if open { "Hide details" } else { "Show details" }
        ))
        .aria_expanded(open)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .focus_visible(|style| style.shadow(vec![crate::primitives::focus_ring_shadow()]))
        .hover(|style| style.bg(content(0.035)))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.toggle_agent_part(key.clone(), !open, start, cx);
        }))
}

fn prose_line(selector: String, text: impl Into<SharedString>) -> AnyElement {
    div()
        .debug_selector(move || selector.clone())
        .min_w_0()
        .truncate()
        .text_size(px(12.5))
        .line_height(px(17.))
        .text_color(content(0.66))
        .child(text.into())
        .into_any_element()
}

fn code_line(selector: String, text: impl Into<SharedString>) -> AnyElement {
    div()
        .debug_selector(move || selector.clone())
        .min_w_0()
        .truncate()
        .font_family(crate::fonts::mono())
        .text_size(px(11.5))
        .line_height(px(17.))
        .text_color(content(0.6))
        .child(text.into())
        .into_any_element()
}

fn time_text(selector: String, text: String) -> Div {
    div()
        .debug_selector(move || selector.clone())
        .flex_shrink_0()
        .text_size(px(11.5))
        .line_height(px(16.))
        .font_features(status::tabular())
        .text_color(content(0.6))
        .child(text)
}

/// The time since `started_at`, ticking on the shared pulse. Under reduced
/// motion it still tells the real time, on each repaint.
pub(crate) fn live_clock(selector: String, started_at: u64, reduced: bool) -> AnyElement {
    let face = move |selector: String| {
        let elapsed = native_code_core::time::now_ms().saturating_sub(started_at);
        time_text(selector, status::clock(elapsed))
    };
    if reduced {
        return face(selector).into_any_element();
    }
    pulse::looping(
        SharedString::from(format!("{selector}-loop")),
        Duration::from_millis(1_000),
        Rate::Low,
        move |_| face(selector.clone()),
    )
    .into_any_element()
}

/// A soft band travelling along the bottom edge of a card at work.
pub(crate) fn sweep(id: SharedString, tone: Hsla, reduced: bool) -> Div {
    let edge = div()
        .absolute()
        .bottom_0()
        // Within the straight run of the edge, clear of the rounded corners.
        .left(px(RADIUS))
        .right(px(RADIUS))
        .h(px(2.))
        .rounded_full()
        .overflow_hidden()
        .bg(content(0.05));
    if reduced {
        return edge.child(div().size_full().bg(tone.opacity(0.35)));
    }
    edge.child(pulse::looping(
        id,
        Duration::from_millis(1_800),
        Rate::Half,
        move |phase| {
            let position = phase.fract() * 1.4 - 0.2;
            div()
                .absolute()
                .top_0()
                .left(relative(position))
                .h_full()
                .w(px(140.))
                .flex()
                .children([(0., 0.6), (0.6, 0.)].map(|(from, to)| {
                    div().h_full().flex_1().bg(gpui::linear_gradient(
                        90.,
                        gpui::linear_color_stop(tone.opacity(from), 0.),
                        gpui::linear_color_stop(tone.opacity(to), 1.),
                    ))
                }))
        },
    ))
}

impl TranscriptView {
    /// The call in this chat that launched the job reported at `at`.
    pub(super) fn job_origin(&self, at: usize) -> Option<JobOrigin> {
        let name = super::phases::job_at(&self.source, at)?.subject?;
        let (from, launch) = self.facts[..at.min(self.facts.len())]
            .iter()
            .enumerate()
            .rev()
            .find_map(|(from, facts)| {
                let launch = facts.as_ref()?.job.as_ref()?;
                (launch.name == name).then(|| (from, launch.clone()))
            })?;
        let started_at = self.source[from].sent_at;
        let took = started_at
            .zip(self.source[at].sent_at)
            .and_then(|(start, end)| end.checked_sub(start));
        Some(JobOrigin {
            launch,
            started_at,
            took,
        })
    }

    /// How far a card that arrived while the reader watched has settled in.
    fn job_entered(&mut self, start: usize, live: bool, reduced: bool) -> f32 {
        let now = Instant::now();
        if live && self.visible && !reduced {
            self.job_motions
                .entry(start)
                .or_insert_with(|| DelegationCardState {
                    born: now,
                    status: String::new(),
                    status_born: None,
                });
        }
        if reduced {
            return 1.;
        }
        self.job_motions.get(&start).map_or(1., |motion| {
            crate::reveal::bezier(motion.entered_at(now), 0.22, 1., 0.36, 1.)
        })
    }

    /// What became of a background job, as a card of its own in the chat.
    /// Shared by threads and Bot chats.
    pub(super) fn job_row(
        &mut self,
        note: &Interjection,
        origin: Option<&JobOrigin>,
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
        let failed = state == State::Failed;
        let reduced = cx.reduce_motion();
        let key = format!("notice:{start}");
        let open = self.agent_panels.part_open(&key, false);
        let turn = self.agent_panels.progress(&key, open).2;
        let entered = self.job_entered(start, live, reduced);

        let (subject, phrase) = caption(&card, false, live);
        let command = card
            .command
            .clone()
            .or_else(|| origin.map(|origin| origin.launch.command.clone()));
        let language = origin.and_then(|origin| origin.launch.language.clone());
        let title = origin
            .and_then(|origin| origin.launch.title.clone())
            .or_else(|| subject.is_none().then(|| phrase.clone()))
            .or_else(|| card.job_title.clone())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| card.title.clone());
        let (glyph, kind) = kind(
            &title,
            command.as_deref(),
            language.as_deref(),
            card.kind == NoticeKind::Process,
        );
        let excerpt = failed.then(|| failure_note(&card)).flatten();
        let outcome = (state == State::Completed)
            .then(|| card.outcome())
            .flatten();
        let readable = command
            .as_deref()
            .and_then(readable_command)
            .filter(|line| *line != title);
        let phrase = match (&subject, state) {
            (None, _) => "Finished".to_owned(),
            (_, State::Completed) if card.status == NoticeStatus::Completed => {
                "Finished without output".into()
            }
            (_, State::Cancelled) => "Stopped before it finished".into(),
            _ => capitalized(&phrase),
        };
        let selector = format!("job-phrase-{start}");
        let line = match (outcome, readable) {
            (Some(outcome), _) => prose_line(selector, outcome),
            (None, Some(command)) => code_line(selector, command),
            (None, None) => prose_line(selector, phrase.clone()),
        };
        let has_detail = command.is_some()
            || !card.detail.trim().is_empty()
            || card.meta.is_some()
            || card.exit_code.is_some();
        let took = origin.and_then(|origin| origin.took).map(status::duration);
        let (word, label) = (
            state_word(state),
            match state {
                State::Running => "Running",
                State::Waiting => "Waiting",
                State::Failed => "Failed",
                State::Cancelled => "Stopped",
                State::NeedsYou => "Needs you",
                State::Completed | State::Idle => "Completed",
            },
        );
        let mut spoken = format!("{title}, {kind}. {label}");
        if let Some(code) = card.exit_code.filter(|_| failed) {
            spoken.push_str(&format!(" with exit code {code}"));
        }
        if let Some(took) = &took {
            spoken.push_str(&format!(" after {took}"));
        }
        if let Some(excerpt) = &excerpt {
            spoken.push_str(&format!(". {excerpt}"));
        }

        let head = heading(
            SharedString::from(format!("job-row-{start}")),
            Heading {
                tile: tile(
                    format!("job-ring-loop-{start}").into(),
                    glyph,
                    state,
                    reduced,
                )
                .debug_selector(move || format!("job-ring-{start}"))
                .into_any_element(),
                title: title.into(),
                kind,
                line,
                time: took
                    .map(|took| time_text(format!("job-time-{start}"), took).into_any_element()),
                state: state_label(
                    format!("job-chip-dot-{start}").into(),
                    state,
                    label,
                    reduced,
                )
                .debug_selector(move || format!("job-state-{start}-{word}"))
                .into_any_element(),
                chevron: has_detail.then_some(turn),
            },
        )
        .debug_selector(move || format!("job-row-{start}"));
        let head = if has_detail {
            opens(head, spoken, open, key.clone(), start, cx)
        } else {
            head.role(Role::Group).aria_label(spoken)
        };

        let mut card_surface = surface(failed.then(|| state.tone()))
            .debug_selector(move || format!("job-surface-{start}"))
            .opacity(0.3 + 0.7 * entered)
            .child(head);
        if let Some(excerpt) = excerpt {
            card_surface = card_surface.child(failure(start, excerpt, card.exit_code));
        }
        if state == State::Running {
            card_surface = card_surface.child(sweep(
                format!("job-sweep-{start}").into(),
                state.tone(),
                reduced,
            ));
        }
        if has_detail && self.agent_panels.part_visible(&key, open) {
            let width = tasks::panel_width(self, start);
            let inner = self.job_detail(&card, origin, command, start, cx);
            let detail = detail_scroll(format!("job-detail-{start}"), inner);
            card_surface = card_surface.child(tasks::disclosure(self, &key, open, width, detail));
        }
        div()
            .py(px(4.))
            .w_full()
            .min_w_0()
            .child(card_surface)
            .into_any_element()
    }

    /// A task the provider still runs, at the tail of the chat until its
    /// result arrives.
    pub(super) fn running_job_row(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(task) = self.running_jobs.get(index).cloned() else {
            return div().into_any_element();
        };
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN))
                    .min_w_0()
                    .px(px(COLUMN_PAD))
                    .py(px(6.))
                    .child(self.running_job_card(&task, cx)),
            )
            .into_any_element()
    }

    fn running_job_card(&mut self, task: &BackgroundTask, cx: &mut Context<Self>) -> AnyElement {
        let state = State::Running;
        let reduced = cx.reduce_motion();
        let id = task.id.clone();
        let start = self.source.len();
        let key = format!("running-job:{id}");
        let open = self.agent_panels.part_open(&key, false);
        let turn = self.agent_panels.progress(&key, open).2;
        let (glyph, kind) = if task.agent {
            ("bot", "Agent")
        } else {
            kind(&task.description, task.command.as_deref(), None, false)
        };
        let line = match task.command.as_deref().and_then(readable_command) {
            Some(command) => code_line(format!("running-job-command-{id}"), command),
            None => prose_line(
                format!("running-job-phrase-{id}"),
                "Its result will appear here",
            ),
        };
        let spoken = format!("{}, {kind}. Running", task.description);
        let head = heading(
            SharedString::from(format!("running-job-{id}")),
            Heading {
                tile: tile(
                    format!("running-job-dot-{id}").into(),
                    glyph,
                    state,
                    reduced,
                )
                .into_any_element(),
                title: task.description.clone().into(),
                kind,
                line,
                time: Some(live_clock(
                    format!("running-job-clock-{id}"),
                    task.started_at,
                    reduced,
                )),
                state: state_label(
                    format!("running-job-chip-{id}").into(),
                    state,
                    "Running",
                    reduced,
                )
                .debug_selector({
                    let id = id.clone();
                    move || format!("running-job-state-{id}-running")
                })
                .into_any_element(),
                chevron: task.command.is_some().then_some(turn),
            },
        )
        .debug_selector({
            let id = id.clone();
            move || format!("running-job-row-{id}")
        });
        let head = if task.command.is_some() {
            opens(head, spoken, open, key.clone(), start, cx)
        } else {
            head.role(Role::Group).aria_label(spoken)
        };
        let mut card = surface(None)
            .debug_selector({
                let id = id.clone();
                move || format!("running-job-card-{id}")
            })
            .child(head);
        if let Some(command) = task
            .command
            .clone()
            .filter(|_| self.agent_panels.part_visible(&key, open))
        {
            let facts = facts([dates::time_of_day(task.started_at)
                .map(|time| ("Started", format!("running-job-started-{id}"), time))]);
            let inner = div()
                .children(facts)
                .child(field(
                    format!("running-job-detail-command-{id}"),
                    "Command",
                    code_block(format!("running-job-command-text-{id}"), false)
                        .child(command.clone())
                        .into_any_element(),
                ))
                .child(div().flex().child(self.copy_button(
                    "running-job",
                    start,
                    "Copy command",
                    command,
                    cx,
                )));
            let width = tasks::panel_width(self, start);
            let detail = detail_scroll(format!("running-job-detail-{id}"), inner);
            card = card.child(tasks::disclosure(self, &key, open, width, detail));
        }
        card.child(sweep(
            format!("running-job-sweep-{id}").into(),
            state.tone(),
            reduced,
        ))
        .into_any_element()
    }

    fn job_detail(
        &mut self,
        card: &NoticeCard,
        origin: Option<&JobOrigin>,
        command: Option<String>,
        start: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let failed = card.status == NoticeStatus::Failed;
        let mut body = div().children(facts([
            origin
                .and_then(|origin| origin.started_at)
                .and_then(dates::time_of_day)
                .map(|time| ("Started", format!("job-started-{start}"), time)),
            origin
                .and_then(|origin| origin.took)
                .map(|took| ("Took", format!("job-took-{start}"), status::duration(took))),
            card.exit_code
                .map(|code| ("Exit code", format!("job-exit-{start}"), code.to_string())),
            card.meta
                .clone()
                .map(|pattern| ("Matched", format!("job-matched-{start}"), pattern)),
        ]));
        if let Some(command) = &command {
            let label = if origin.is_some_and(|origin| origin.launch.language.is_some()) {
                "Code"
            } else {
                "Command"
            };
            body = body.child(field(
                format!("job-command-{start}"),
                label,
                code_block(format!("job-command-text-{start}"), false)
                    .child(command.clone())
                    .into_any_element(),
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
                                .text_color(content(0.55))
                                .child(format!("Last {MAX_DETAIL_LINES} of {total} lines")),
                        )
                    })
                    .children(shown.iter().map(line))
                    .into_any_element(),
            ));
        }
        if let Some(hint) = card.hint.clone().filter(|_| failed) {
            body = body.child(value(hint, content(0.66)));
        }
        let text = [command.as_deref(), Some(card.detail.as_str())]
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
}

pub(crate) fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// A state worth a second look gets a chip; one that went as planned stays
/// quiet, since the tile already marks it.
fn state_label(id: SharedString, state: State, label: &'static str, reduced: bool) -> Div {
    if state == State::Completed {
        div()
            .flex_shrink_0()
            .text_size(px(11.5))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(state.tone())
            .child(label)
    } else {
        status::chip_labeled(id, state, label, reduced)
    }
}

/// Why a job failed, in its own words.
fn failure(start: usize, excerpt: String, exit_code: Option<i32>) -> Div {
    let tone = State::Failed.tone();
    div()
        .debug_selector(move || format!("job-note-{start}"))
        .mx(px(12.))
        .mb(px(12.))
        .min_w_0()
        .rounded(px(9.))
        .border_1()
        .border_color(tone.opacity(0.18))
        .bg(tone.opacity(if is_light() { 0.05 } else { 0.08 }))
        .px(px(10.))
        .py(px(7.))
        .flex()
        .items_start()
        .gap(px(8.))
        .child(
            icon("alert-circle", 13.)
                .flex_shrink_0()
                .mt(px(2.))
                .text_color(tone),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .line_clamp(3)
                .font_family(crate::fonts::mono())
                .text_size(px(11.5))
                .line_height(px(17.))
                .text_color(tone)
                .child(excerpt),
        )
        .when_some(exit_code, |d, code| {
            d.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .font_features(status::tabular())
                    .text_color(tone)
                    .child(format!("Exit {code}")),
            )
        })
}

/// Short facts side by side, wrapping when the card is narrow.
fn facts<const N: usize>(facts: [Option<(&'static str, String, String)>; N]) -> Option<Div> {
    let facts: Vec<_> = facts.into_iter().flatten().collect();
    (!facts.is_empty()).then(|| {
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(28.))
            .gap_y(px(8.))
            .children(
                facts.into_iter().map(|(label, selector, text)| {
                    field(selector, label, value(text, content(0.86)))
                }),
            )
    })
}

fn detail_scroll(selector: String, inner: Div) -> AnyElement {
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .w_full()
        .min_w_0()
        .max_h(px(260.))
        .overflow_y_scroll()
        .border_t_1()
        .border_color(content(0.07))
        .p(px(12.))
        .child(inner.w_full().min_w_0().flex().flex_col().gap(px(12.)))
        .into_any_element()
}
