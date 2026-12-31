//! Inline Bot activity card in the chat transcript.
//!
//! The panel reuses [`TranscriptView::activity`] so tool calls, reasoning,
//! connector cards and phase headers render through the same rows as the rest
//! of the transcript. Only a bounded, per-turn card lives in the parent list.
use super::TranscriptView;
use crate::theme::*;
use gpui::{AnyElement, Context, Role, SharedString, div, prelude::*, px};
use native_code_core::tool::{ToolCall, ToolState};
use native_code_core::transcript::Row;
use std::collections::HashSet;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActivityStatus {
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl ActivityStatus {
    fn semantic(self) -> crate::status::State {
        match self {
            Self::Running => crate::status::State::Running,
            Self::Completed => crate::status::State::Completed,
            Self::Failed => crate::status::State::Failed,
            Self::Cancelled => crate::status::State::Cancelled,
        }
    }

    fn slug(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ActivityStats {
    steps: usize,
    running: usize,
    completed: usize,
    failed: usize,
    cancelled: usize,
}

/// What the newest running tool works on, when that reads as words: the file
/// it touches or the command's own description, never the raw command.
fn running_detail_of(facts: &super::ToolFacts) -> Option<String> {
    let shown = facts.call.presentation();
    let detail = match shown.action.as_str() {
        "Read" | "Edit" | "Write" => shown.target.rsplit(['/', '\\']).next()?.to_owned(),
        "Run" => shown.description?,
        _ => return None,
    };
    let detail = detail.trim();
    (!detail.is_empty()).then(|| detail.chars().take(160).collect())
}

impl ActivityStats {
    /// Stats over a turn's source range, reading cached tool facts instead of
    /// parsing rows again.
    fn from_transcript(
        source: &[Row],
        facts: &[Option<std::sync::Arc<super::ToolFacts>>],
        start: usize,
        end: usize,
        live: bool,
    ) -> (Self, ActivityStatus) {
        let mut stats = Self::default();
        let end = end.min(source.len());
        let mut at = start.min(end);
        while at < end {
            let mut next = at + 1;
            while next < end && !source[next].first {
                next += 1;
            }
            let row = &source[at];
            let card = super::phases::job_at(source, at);
            let active = matches!(row.role.as_str(), "tool" | "reasoning") || card.is_some();
            let image = row.role == "tool"
                && facts
                    .get(at)
                    .and_then(|facts| facts.as_deref())
                    .is_some_and(super::ToolFacts::is_image_card);
            if active && !image {
                stats.steps += 1;
                if let Some(card) = card {
                    match card.as_call().state {
                        ToolState::Failed => stats.failed += 1,
                        ToolState::Cancelled => stats.cancelled += 1,
                        ToolState::Running | ToolState::Completed => stats.completed += 1,
                    }
                } else if row.role == "tool" {
                    match facts.get(at).and_then(|facts| facts.as_deref()) {
                        Some(facts) => match facts.call.state {
                            ToolState::Running => stats.running += 1,
                            ToolState::Completed => stats.completed += 1,
                            ToolState::Failed => stats.failed += 1,
                            ToolState::Cancelled => stats.cancelled += 1,
                        },
                        None => stats.completed += 1,
                    }
                }
            }
            at = next;
        }
        let status = if stats.running > 0 || live {
            ActivityStatus::Running
        } else if stats.failed > 0 {
            ActivityStatus::Failed
        } else if stats.cancelled > 0 {
            ActivityStatus::Cancelled
        } else {
            ActivityStatus::Completed
        };
        (stats, status)
    }

    #[cfg(test)]
    fn from_rows(rows: &[Row], live: bool) -> (Self, ActivityStatus) {
        let mut stats = Self::default();
        let mut at = 0;
        while at < rows.len() {
            let mut end = at + 1;
            while end < rows.len() && !rows[end].first {
                end += 1;
            }
            stats.steps += 1;
            if let Some(card) = super::phases::job_at(rows, at) {
                match card.as_call().state {
                    ToolState::Failed => stats.failed += 1,
                    ToolState::Cancelled => stats.cancelled += 1,
                    // A job outlives the turn, so a running one does not keep
                    // the turn itself running.
                    ToolState::Running | ToolState::Completed => stats.completed += 1,
                }
            } else if rows[at].role == "tool" {
                let text: String = rows[at..end].iter().map(|r| r.text.as_str()).collect();
                if let Some(call) = super::parse_tool(&text) {
                    match call.state {
                        ToolState::Running => stats.running += 1,
                        ToolState::Completed => stats.completed += 1,
                        ToolState::Failed => stats.failed += 1,
                        ToolState::Cancelled => stats.cancelled += 1,
                    }
                } else {
                    stats.completed += 1;
                }
            }
            at = end;
        }
        let status = if stats.running > 0 || live {
            ActivityStatus::Running
        } else if stats.failed > 0 {
            ActivityStatus::Failed
        } else if stats.cancelled > 0 {
            ActivityStatus::Cancelled
        } else {
            ActivityStatus::Completed
        };
        (stats, status)
    }

    fn steps_label(self) -> String {
        if self.steps == 1 {
            "1 step".into()
        } else {
            format!("{} steps", self.steps)
        }
    }
}

pub(super) fn format_duration(duration: Duration) -> String {
    crate::status::duration(duration.as_millis() as u64)
}

fn is_activate(event: &gpui::KeyDownEvent) -> bool {
    let key = event.keystroke.key.to_ascii_lowercase();
    key == "enter" || key == "space"
}

/// The turn's compact meta-line numbers: steps, memory events and duration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BotTurnMeta {
    pub(super) steps: usize,
    pub(super) memory_saved: usize,
    pub(super) memory_forgotten: usize,
    pub(super) duration: Option<Duration>,
}

/// Recognizes an app action that writes or removes a memory fact.
fn memory_event(call: &ToolCall) -> Option<bool> {
    if !matches!(call.state, ToolState::Completed | ToolState::Running) {
        return None;
    }
    let action = if native_code_core::tool::app_tool(&call.name) {
        serde_json::from_str::<serde_json::Value>(&call.input)
            .ok()?
            .get("action")?
            .as_str()?
            .to_owned()
    } else {
        let shown = call.presentation();
        shown
            .command
            .as_deref()
            .and_then(native_code_core::tool::app_cli_action)?
            .to_owned()
    };
    match action.as_str() {
        "memory.add" | "memory.replace" => Some(true),
        "memory.remove" | "memory.forget" => Some(false),
        _ => None,
    }
}

impl TranscriptView {
    pub(crate) fn activity_enabled(&self) -> bool {
        self.show_activity
    }

    /// The end of the source range an activity view reads for `turn`.
    pub(super) fn activity_end(&self, turn: usize) -> usize {
        if turn >= self.source.len() {
            return turn;
        }
        if self.bot {
            self.bot_group_end(turn)
        } else {
            (turn..self.source.len())
                .find(|&at| self.source[at].is_prompt())
                .unwrap_or(self.source.len())
        }
    }

    /// The newest running tool call of `turn` from cached facts.
    fn newest_running_fact(
        &self,
        turn: usize,
        end: usize,
    ) -> Option<std::sync::Arc<super::ToolFacts>> {
        (turn..end.min(self.source.len()))
            .rev()
            .find(|&at| self.source[at].first && self.source[at].role == "tool")
            .and_then(|at| self.facts.get(at).and_then(Clone::clone))
            .filter(|facts| facts.call.state == ToolState::Running)
    }

    /// The source rows (tool calls, reasoning and background jobs) that make
    /// up `turn`. A split notice keeps all its chunks so its JSON decodes.
    pub(super) fn activity_rows_for(&self, turn: usize) -> Vec<Row> {
        if turn >= self.source.len() {
            return Vec::new();
        }
        let end = self.activity_end(turn);
        let mut rows = Vec::new();
        let mut at = turn;
        while at < end {
            let mut next = at + 1;
            while next < end && !self.source[next].first {
                next += 1;
            }
            let row = &self.source[at];
            let included = matches!(row.role.as_str(), "tool" | "reasoning")
                || super::phases::job_at(&self.source, at).is_some();
            let image_tool = row.role == "tool"
                && self
                    .facts
                    .get(at)
                    .and_then(|facts| facts.as_deref())
                    .is_some_and(super::ToolFacts::is_image_card);
            if included && !image_tool {
                rows.extend_from_slice(&self.source[at..next]);
            }
            at = next;
        }
        rows
    }

    pub(super) fn activity_live(&self, turn: usize) -> bool {
        self.streaming && self.bot_live_group() == Some(turn)
    }

    /// Replace the child panel's rows, keeping its scroll and disclosures when
    /// the live trail only grew or one tool changed state.
    pub(super) fn refresh_activity(&mut self, rows: Vec<Row>, live: bool, cx: &mut Context<Self>) {
        if self.source != rows {
            let shrunk = rows.len() < self.source.len();
            let prefix = self
                .source
                .iter()
                .zip(rows.iter())
                .take_while(|(old, new)| old == new)
                .count();
            if shrunk {
                if self.source[rows.len()..]
                    .iter()
                    .any(|row| row.role == "visual")
                {
                    self.source.truncate(rows.len());
                    self.facts.truncate(rows.len());
                    self.invalidate_analysis();
                    self.latest_visuals = super::visuals::latest_publications(&self.source);
                } else {
                    self.source.truncate(rows.len());
                    self.facts.truncate(rows.len());
                    self.invalidate_analysis();
                }
                self.source_bytes = self
                    .source
                    .iter()
                    .map(|row| row.text.capacity().saturating_add(row.role.capacity()))
                    .sum();
            }
            if prefix < rows.len() {
                self.patch(prefix, rows[prefix..].to_vec(), cx);
            } else if shrunk {
                self.rebuild(0, cx);
            }
        }
        if self.streaming != live {
            self.streaming(live, cx);
        }
    }

    pub(super) fn sync_activity_panels(&mut self, cx: &mut Context<Self>) {
        // Activity panels only exist in Bot chats; plain transcripts skip the
        // per-row scans entirely on every streaming update.
        if !self.bot {
            return;
        }
        let open: Vec<usize> = self.activity_open.iter().copied().collect();
        for turn in open {
            let rows = self.activity_rows_for(turn);
            let live = self.activity_live(turn);
            let view = if let Some(view) = self.activity_panels.get(&turn) {
                view.clone()
            } else {
                let view = cx.new(|cx| Self::activity(rows.clone(), cx));
                self.activity_panels.insert(turn, view.clone());
                view
            };
            view.update(cx, |view, cx| view.refresh_activity(rows, live, cx));
        }
        let closed: Vec<usize> = self
            .activity_panels
            .keys()
            .filter(|turn| !self.activity_open.contains(turn))
            .copied()
            .collect();
        for turn in closed {
            if let Some(view) = self.activity_panels.get(&turn).cloned() {
                view.update(cx, |view, cx| {
                    if view.streaming {
                        view.streaming(false, cx);
                    }
                });
            }
        }
        let still_shown: HashSet<usize> = self
            .rows
            .iter()
            .filter_map(|row| match row.body {
                super::Body::Activity { turn } => Some(turn),
                _ => None,
            })
            .collect();
        self.activity_panels
            .retain(|turn, _| self.activity_open.contains(turn) || still_shown.contains(turn));
    }

    pub(crate) fn toggle_activity(&mut self, turn: usize, cx: &mut Context<Self>) {
        if !self.show_activity {
            return;
        }
        if self.activity_open.remove(&turn) {
            if let Some(view) = self.activity_panels.get(&turn).cloned() {
                view.update(cx, |view, cx| {
                    if view.streaming {
                        view.streaming(false, cx);
                    }
                });
            }
        } else {
            self.activity_open.insert(turn);
        }
        self.list.pause_following_tail();
        let from = self.prompt_start(turn);
        let from = from.min(self.source.len().saturating_sub(1));
        self.rebuild(from, cx);
    }

    /// Steps, memory saves/forgets and elapsed time for the turn's meta line.
    pub(super) fn bot_turn_meta(&self, turn: usize, live: bool) -> BotTurnMeta {
        let end = self.activity_end(turn);
        let (stats, _) = ActivityStats::from_transcript(&self.source, &self.facts, turn, end, live);
        let mut memory_saved = 0;
        let mut memory_forgotten = 0;
        let mut at = turn;
        while at < end {
            let mut next = at + 1;
            while next < end && !self.source[next].first {
                next += 1;
            }
            if self.source[at].role == "tool"
                && let Some(facts) = self.facts.get(at).and_then(|facts| facts.as_deref())
                && let Some(saved) = memory_event(&facts.call)
            {
                if saved {
                    memory_saved += 1;
                } else {
                    memory_forgotten += 1;
                }
            }
            at = next;
        }
        BotTurnMeta {
            steps: stats.steps.max(1),
            memory_saved,
            memory_forgotten,
            duration: self.turn_duration(turn, live),
        }
    }

    fn turn_duration(&self, turn: usize, live: bool) -> Option<Duration> {
        if live {
            return self.started.map(|started| started.elapsed());
        }
        let mut best = self.elapsed.get(&turn).copied();
        for (run, duration) in &self.elapsed {
            if self.bot_group_start(*run) == turn {
                best = Some(best.map_or(*duration, |old| old.max(*duration)));
            }
        }
        for (run, info) in &self.turns {
            if info.duration_ms > 0 && self.bot_group_start(*run) == turn {
                let duration = Duration::from_millis(info.duration_ms);
                best = Some(best.map_or(duration, |old| old.max(duration)));
            }
        }
        best
    }

    /// The running step of a live Bot turn, as a compact card that expands into
    /// the full activity panel. It reads the rows the runtime streams.
    pub(super) fn live_step_row(&mut self, turn: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some((_, label)) = self.bot_activity().filter(|(group, _)| *group == turn) else {
            return div().into_any_element();
        };
        let end = self.activity_end(turn);
        let newest = self.newest_running_fact(turn, end);
        // The app's own row, right above, already says what it is doing.
        let label = newest
            .as_ref()
            .and_then(|facts| facts.connector.as_ref())
            .map_or(label, |app| format!("Waiting for {}…", app.app_name));
        let (stats, _) = ActivityStats::from_transcript(&self.source, &self.facts, turn, end, true);
        let detail = newest
            .as_deref()
            .and_then(running_detail_of)
            .filter(|detail| !label.contains(detail.as_str()));
        let duration = self
            .turn_duration(turn, true)
            .filter(|duration| duration.as_millis() > 0)
            .map(format_duration);
        let steps = stats.steps_label();
        let reduced = cx.reduce_motion();
        let indicator: AnyElement = if reduced {
            div()
                .debug_selector(|| "bot-live-step-static".into())
                .child(crate::status::state_icon(
                    crate::status::State::Running,
                    12.,
                ))
                .into_any_element()
        } else {
            div()
                .debug_selector(|| "bot-live-step-spinner".into())
                .size(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::session_mark::spinner(
                    SharedString::from(format!("live-step-spinner-{turn}")),
                    crate::pulse::Rate::Half,
                ))
                .into_any_element()
        };
        let text: AnyElement = if reduced {
            div().child(label.clone()).into_any_element()
        } else {
            crate::activity::shimmer(
                label.clone(),
                self.started.map_or(0., |s| s.elapsed().as_secs_f32()),
            )
        };
        div()
            .id(("bot-live-step", turn))
            .debug_selector(move || format!("bot-live-step-{turn}"))
            .role(Role::Button)
            .aria_label(format!("{label} · {steps}. Show activity"))
            .aria_expanded(false)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .w_full()
            .max_w(px(520.))
            .min_w_0()
            .h(px(34.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(12.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.025))
            .hover(|s| s.bg(content(0.05)))
            .text_size(px(12.))
            .line_height(px(18.))
            .child(indicator)
            .child(
                div()
                    .debug_selector(|| "bot-live-step-label".into())
                    .min_w_0()
                    .truncate()
                    .text_color(content(0.7))
                    .child(text),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(content(0.38))
                    .children(detail),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(content(0.38))
                    .font_features(crate::right_panel::tabular())
                    .child(match duration {
                        Some(duration) => format!("{steps} · {duration}"),
                        None => steps,
                    }),
            )
            .child(
                icon("chevron-right", 12.)
                    .text_color(content(0.35))
                    .flex_shrink_0(),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_activity(turn, cx)))
            .into_any_element()
    }

    pub(super) fn activity_panel_row(
        &mut self,
        turn: usize,
        _message_start: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = self.activity_rows_for(turn);
        let live = self.activity_live(turn);
        let view = if let Some(view) = self.activity_panels.get(&turn) {
            view.clone()
        } else {
            let view = cx.new(|cx| Self::activity(rows.clone(), cx));
            self.activity_panels.insert(turn, view.clone());
            view
        };
        if self.activity_open.contains(&turn) {
            view.update(cx, |view, cx| view.refresh_activity(rows.clone(), live, cx));
        } else if view.read(cx).streaming {
            view.update(cx, |view, cx| view.streaming(false, cx));
        }
        let end = self.activity_end(turn);
        let (stats, status) =
            ActivityStats::from_transcript(&self.source, &self.facts, turn, end, live);
        let duration = self.turn_duration(turn, live);
        let reduced = cx.reduce_motion();
        let steps_label = stats.steps_label();
        let status_label = match status {
            ActivityStatus::Running => "Running".to_owned(),
            ActivityStatus::Completed => "Completed".to_owned(),
            ActivityStatus::Failed if stats.failed > 1 => format!("{} failed", stats.failed),
            ActivityStatus::Failed => "Failed".to_owned(),
            ActivityStatus::Cancelled => "Cancelled".to_owned(),
        };
        let state_selector = status.slug();
        let status_chip = crate::status::chip_labeled(
            SharedString::from(format!("activity-status-dot-{turn}")),
            status.semantic(),
            status_label.clone(),
            reduced,
        )
        .debug_selector(move || format!("bot-activity-status-{turn}-{state_selector}"));
        let header = div()
            .id(("bot-activity-header", turn))
            .debug_selector(move || format!("bot-activity-header-{turn}"))
            .role(Role::Button)
            .aria_label(format!("Hide activity · {steps_label}"))
            .aria_expanded(true)
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .w_full()
            .min_w_0()
            .h(px(34.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(7.))
            .rounded_t(px(10.))
            .hover(|style| style.bg(content(0.04)))
            .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                if is_activate(event) {
                    this.toggle_activity(turn, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_activity(turn, cx)))
            .child(
                icon("list-bullet", 14.)
                    .text_color(content(0.5))
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.5))
                    .line_height(px(18.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.86))
                    .child("Activity"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(content(0.3))
                    .child("·"),
            )
            .child(
                div()
                    .debug_selector(move || format!("bot-activity-count-{turn}"))
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.58))
                    .child(steps_label.clone()),
            )
            .child(div().flex_1().min_w(px(4.)))
            .child(div().flex_shrink_0().child(status_chip))
            .when_some(duration, |d, duration| {
                d.child(
                    div()
                        .debug_selector(move || format!("bot-activity-duration-{turn}"))
                        .flex_shrink_0()
                        .text_size(px(11.))
                        .line_height(px(16.))
                        .text_color(content(0.4))
                        .font_features(crate::status::tabular())
                        .child(format_duration(duration)),
                )
            })
            .child(
                icon("chevron-up", 13.)
                    .text_color(content(0.4))
                    .flex_shrink_0(),
            );
        let body = if rows.is_empty() {
            div()
                .w_full()
                .h(px(40.))
                .flex()
                .items_center()
                .px(px(12.))
                .border_t_1()
                .border_color(content(0.06))
                .text_size(px(12.))
                .text_color(content(0.45))
                .child(if live {
                    "Waiting for work…"
                } else {
                    "No activity in this turn."
                })
                .into_any_element()
        } else {
            let height = (((rows.len() + 1) as f32) * 28. + 14.).clamp(56., 280.);
            div()
                .debug_selector(move || format!("bot-activity-body-{turn}"))
                .w_full()
                .min_w_0()
                .h(px(height))
                .border_t_1()
                .border_color(content(0.06))
                .overflow_hidden()
                .child(view)
                .into_any_element()
        };
        div()
            .id(("bot-activity-panel", turn))
            .debug_selector(move || format!("bot-activity-panel-{turn}"))
            .role(Role::Group)
            .aria_label(format!("Activity · {steps_label}"))
            .w_full()
            .min_w_0()
            .mb_1()
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.09))
            .bg(content(0.028))
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_row(state: ToolState) -> Row {
        let mut call = ToolCall::new("call", "connectors_execute");
        call.input = r#"{"tool_slug":"GMAIL_FETCH_EMAILS","arguments":{}}"#.into();
        call.state = state;
        Row {
            role: "tool".into(),
            text: serde_json::to_string(&call).unwrap(),
            first: true,
            sent_at: None,
        }
    }

    #[test]
    fn stats_count_steps_and_pick_the_overall_state() {
        let running = [tool_row(ToolState::Completed), tool_row(ToolState::Running)];
        let (stats, status) = ActivityStats::from_rows(&running, true);
        assert_eq!(stats.steps, 2);
        assert_eq!((stats.running, stats.completed), (1, 1));
        assert_eq!(status, ActivityStatus::Running);
        assert_eq!(stats.steps_label(), "2 steps");

        let failed = [tool_row(ToolState::Failed)];
        let (stats, status) = ActivityStats::from_rows(&failed, false);
        assert_eq!(stats.failed, 1);
        assert_eq!(status, ActivityStatus::Failed);
        assert_eq!(stats.steps_label(), "1 step");

        let cancelled = [tool_row(ToolState::Cancelled)];
        let (_, status) = ActivityStats::from_rows(&cancelled, false);
        assert_eq!(status, ActivityStatus::Cancelled);

        let reason = [Row {
            role: "reasoning".into(),
            text: "**Planning**".into(),
            first: true,
            sent_at: None,
        }];
        let (stats, status) = ActivityStats::from_rows(&reason, false);
        assert_eq!(stats.steps, 1);
        assert_eq!(status, ActivityStatus::Completed);
    }

    #[test]
    fn duration_formats_under_and_over_a_minute() {
        assert_eq!(format_duration(Duration::from_millis(40)), "40ms");
        assert_eq!(format_duration(Duration::from_millis(1200)), "1.2s");
        assert_eq!(format_duration(Duration::from_secs(12)), "12s");
        assert_eq!(format_duration(Duration::from_secs(125)), "2m 5s");
    }
}
