//! What a turn did, grouped for the chat. Routine work (reasoning, tool calls
//! and background jobs) shares a quiet phase until assistant prose starts the
//! next one. Work in a connected app stands on its own, one run per app, and a
//! background job that failed stays out where it can be seen.
use native_code_core::{
    tool::{ConnectorPresentation, ToolCall, ToolState, tasks::Panel},
    transcript::{Interjection, NoticeCard, Row},
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct Phases {
    groups: Vec<Group>,
    messages: HashMap<usize, usize>,
    pub hidden: HashSet<usize>,
    /// Delegated runs stay outside the work fold until their turn settles.
    /// Failed or cancelled runs retain that row so their report stays visible,
    /// and so does a background job that failed.
    pub pinned: HashSet<usize>,
    /// Running reports a later report of the same job has replaced.
    pub superseded: HashSet<usize>,
    pub runs: Vec<ConnectorRun>,
}
pub(crate) struct Group {
    pub start: usize,
    pub end: usize,
    pub last: usize,
    pub steps: usize,
    pub calls: Vec<ToolCall>,
}
impl Phases {
    pub fn at(&self, message: usize) -> Option<&Group> {
        self.messages.get(&message).map(|&i| &self.groups[i])
    }
    /// Takes a step out of its phase once a card outside the phase shows it,
    /// so the phase only counts what it still holds.
    pub fn absorb(&mut self, message: usize, call: &str) {
        let Some(group) = self.messages.remove(&message) else {
            return;
        };
        let rest = self
            .messages
            .iter()
            .filter_map(|(&at, &other)| (other == group).then_some(at));
        let (first, last) = rest.fold((None, None), |(first, last), at| {
            (
                Some(first.map_or(at, |first: usize| first.min(at))),
                last.max(Some(at)),
            )
        });
        let group = &mut self.groups[group];
        group.steps -= 1;
        if let Some(index) = group.calls.iter().position(|other| other.id == call) {
            group.calls.remove(index);
        }
        if let (Some(first), Some(last)) = (first, last) {
            group.start = first;
            group.last = last;
        }
    }
}

/// Consecutive calls to one connected app, shown as a single row.
#[derive(Clone)]
pub(crate) struct ConnectorRun {
    /// The source row of the first call, which owns the displayed row.
    pub start: usize,
    pub steps: Vec<RunStep>,
}
#[derive(Clone)]
pub(crate) enum RunStep {
    Call {
        at: usize,
        call: Arc<ToolCall>,
        shown: Box<ConnectorPresentation>,
    },
    /// What the agent thought between two calls to the same app.
    Thought { at: usize, text: String },
}
impl RunStep {
    fn at(&self) -> usize {
        match self {
            Self::Call { at, .. } | Self::Thought { at, .. } => *at,
        }
    }
}
impl ConnectorRun {
    pub fn calls(&self) -> impl DoubleEndedIterator<Item = (&ToolCall, &ConnectorPresentation)> {
        self.steps.iter().filter_map(|step| match step {
            RunStep::Call { call, shown, .. } => Some((&**call, &**shown)),
            RunStep::Thought { .. } => None,
        })
    }
    pub fn app(&self) -> &ConnectorPresentation {
        self.calls().next().expect("a run opens with a call").1
    }
    /// The run is in flight while any call is; afterwards its last call says
    /// how it went, since an agent often recovers from an earlier failure.
    pub fn state(&self) -> ToolState {
        if self
            .calls()
            .any(|(call, _)| call.state == ToolState::Running)
        {
            return ToolState::Running;
        }
        self.calls()
            .next_back()
            .map_or(ToolState::Completed, |(call, _)| call.state.clone())
    }
    /// What the run is doing, or everything it did, in a few words.
    pub fn phrase(&self) -> String {
        let state = self.state();
        if state != ToolState::Completed {
            return self
                .calls()
                .rfind(|(call, _)| call.state == state)
                .map(|(_, shown)| shown.title.clone())
                .unwrap_or_default();
        }
        let mut done: Vec<&str> = Vec::new();
        for (call, shown) in self.calls() {
            if call.state == ToolState::Completed && !done.contains(&shown.title.as_str()) {
                done.push(&shown.title);
            }
        }
        let lower = |text: &str| {
            let mut chars = text.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_lowercase().chain(chars).collect()
            })
        };
        match done.as_slice() {
            [] => String::new(),
            [only] => (*only).to_owned(),
            [first, second] => format!("{first} and {}", lower(second)),
            [first, second, rest @ ..] => {
                format!("{first}, {} and {} more", lower(second), rest.len())
            }
        }
    }
}

/// One run per app, at its first call: how a settled turn or a Bot's reply
/// sums up its connector work.
pub(crate) fn runs_by_app(runs: Vec<ConnectorRun>) -> Vec<ConnectorRun> {
    let mut merged: Vec<ConnectorRun> = Vec::new();
    for run in runs {
        match merged
            .iter_mut()
            .find(|other| other.app().app_id == run.app().app_id)
        {
            Some(other) => other.steps.extend(run.steps),
            None => merged.push(run),
        }
    }
    merged
}

/// The background job a row reports, when it reports one.
pub(crate) fn job(row: &Row) -> Option<NoticeCard> {
    if row.role != "interjection" || !row.first {
        return None;
    }
    let note = serde_json::from_str::<Interjection>(&row.text).ok()?;
    (!note.is_hidden_marker())
        .then(|| note.card())
        .filter(NoticeCard::is_job)
}
/// Work a settled turn folds away: tools and background jobs.
pub(crate) fn is_work(row: &Row) -> bool {
    row.role == "tool" || job(row).is_some()
}
/// Whether a later report in the same turn speaks for this job.
fn reported_again(rows: &[Row], at: usize, card: &NoticeCard) -> bool {
    card.subject.is_some()
        && rows[at + 1..]
            .iter()
            .take_while(|row| !row.is_prompt())
            .filter_map(job)
            .any(|later| later.subject == card.subject)
}

struct Collector {
    result: Phases,
    members: Vec<usize>,
    calls: Vec<ToolCall>,
    /// The latest connector run can still take the next call to its app.
    run_open: bool,
}
impl Collector {
    /// Closes the phase being collected before `end`.
    fn flush(&mut self, end: usize) {
        if let (Some(&start), Some(&last)) = (self.members.first(), self.members.last()) {
            for &at in &self.members {
                self.result.messages.insert(at, self.result.groups.len());
            }
            self.result.groups.push(Group {
                start,
                end,
                last,
                steps: self.members.len(),
                calls: std::mem::take(&mut self.calls),
            });
            self.members.clear();
        }
        self.run_open = false;
    }
    fn connector(
        &mut self,
        rows: &[Row],
        at: usize,
        call: Arc<ToolCall>,
        shown: ConnectorPresentation,
    ) {
        let step = RunStep::Call {
            at,
            call,
            shown: Box::new(shown),
        };
        let RunStep::Call { shown, .. } = &step else {
            unreachable!()
        };
        // Only thoughts stood between this call and the run before it.
        let continues = self.run_open
            && self.calls.is_empty()
            && self
                .result
                .runs
                .last()
                .is_some_and(|run| run.app().app_id == shown.app_id);
        if continues {
            let thoughts = std::mem::take(&mut self.members);
            let run = self.result.runs.last_mut().expect("checked above");
            for at in thoughts {
                run.steps.push(RunStep::Thought {
                    at,
                    text: message_text(rows, at),
                });
            }
            run.steps.push(step);
        } else {
            self.flush(at);
            self.result.runs.push(ConnectorRun {
                start: at,
                steps: vec![step],
            });
        }
        self.run_open = true;
    }
}
fn message_end(rows: &[Row], at: usize) -> usize {
    (at + 1..rows.len())
        .find(|&i| rows[i].first)
        .unwrap_or(rows.len())
}
fn message_text(rows: &[Row], at: usize) -> String {
    rows[at..message_end(rows, at)]
        .iter()
        .map(|row| row.text.as_str())
        .collect()
}

/// Parses tool rows on the fly; callers with cached facts use
/// [`collect_with_facts`] to avoid decoding them again.
pub(crate) fn collect(rows: &[Row], from: usize, streaming: bool) -> Phases {
    let facts = super::tool_facts_for(rows);
    collect_with_facts(rows, &facts, from, streaming)
}

/// Summary of a turn's calls, without the tool output.
fn trimmed_call(call: &ToolCall) -> ToolCall {
    let mut panel = call.panel.clone();
    if let Some(Panel::Agent(run)) = &mut panel {
        run.steps.clear();
    }
    ToolCall {
        id: call.id.clone(),
        name: call.name.clone(),
        input: call.input.clone(),
        output: String::new(),
        state: call.state.clone(),
        panel,
        display: call.display.clone(),
    }
}

pub(crate) fn collect_with_facts(
    rows: &[Row],
    facts: &[Option<Arc<super::ToolFacts>>],
    from: usize,
    streaming: bool,
) -> Phases {
    let mut work = Collector {
        result: Phases::default(),
        members: Vec::new(),
        calls: Vec::new(),
        run_open: false,
    };
    let live_turn = streaming.then(|| rows.iter().rposition(Row::is_prompt).map_or(0, |i| i + 1));
    let turn = rows[..from]
        .iter()
        .rposition(Row::is_prompt)
        .map_or(0, |i| i + 1);
    let mut leading = !rows[turn..from]
        .iter()
        .any(|r| r.role == "tool" || (r.role == "assistant" && !r.text.trim().is_empty()));
    // Only rebuild the changed suffix; older tool payloads stay virtualized.
    let mut at = from;
    while at < rows.len() {
        let end = message_end(rows, at);
        let role = rows[at].role.as_str();
        let readable = rows[at..end].iter().any(|r| !r.text.trim().is_empty());
        if matches!(role, "reasoning" | "assistant") && !readable {
            work.result.hidden.insert(at);
        } else if role == "reasoning" {
            work.members.push(at);
        } else if let Some(card) = job(&rows[at]) {
            // Background jobs keep a result card of their own in the chat;
            // only a report a later one replaced is history.
            let call = card.as_call();
            let superseded = matches!(call.state, ToolState::Running | ToolState::Failed)
                && reported_again(rows, at, &card);
            if superseded {
                work.result.superseded.insert(at);
            }
            work.result.pinned.insert(at);
            work.flush(at);
            leading = false;
        } else if role == "tool"
            && let Some(facts) = facts.get(at).and_then(|facts| facts.as_deref())
        {
            let standalone = match facts.panel {
                Some(Panel::Agent(_))
                    if live_turn.is_some_and(|turn| at >= turn)
                        || matches!(facts.call.state, ToolState::Failed | ToolState::Cancelled) =>
                {
                    work.result.pinned.insert(at);
                    true
                }
                Some(Panel::Tasks(_)) => true,
                _ => false,
            };
            leading = false;
            if standalone {
                work.flush(at);
                at = end;
                continue;
            }
            if facts.panel.is_none()
                && let Some(shown) = facts.connector.clone()
            {
                work.connector(rows, at, facts.call.clone(), shown);
                at = end;
                continue;
            }
            // Keep compaction and handoffs visible as their own step instead of
            // burying them in an unrelated group of reads, commands or reasoning.
            let compaction = facts.call.is_milestone();
            if compaction {
                work.flush(at);
            }
            work.members.push(at);
            // Summaries never need command output; do not retain another copy.
            work.calls.push(trimmed_call(&facts.call));
            if compaction {
                work.flush(end);
            }
        } else if matches!(role, "visual" | "artifact") {
            // A visual or artifact published mid-work belongs to that work; it
            // must not split the group around the call that published it.
        } else {
            // React's first assistant message replaces the initial private think.
            if role == "assistant" && leading && work.calls.is_empty() {
                let thoughts = std::mem::take(&mut work.members);
                work.result.hidden.extend(thoughts);
            }
            work.flush(at);
            if rows[at].is_prompt() {
                leading = true;
            } else if role != "system" {
                leading = false;
            }
        }
        at = end;
    }
    work.flush(rows.len());
    work.result
}

/// The connector rows a rebuild shows, by the source row each one sits at.
#[derive(Default)]
pub(crate) struct ShownRuns {
    runs: HashMap<usize, Arc<ConnectorRun>>,
    members: HashSet<usize>,
}
impl ShownRuns {
    pub fn new(runs: Vec<ConnectorRun>) -> Self {
        let mut shown = Self::default();
        for run in runs {
            shown.members.extend(run.steps.iter().map(RunStep::at));
            shown.runs.insert(run.start, Arc::new(run));
        }
        shown
    }
    pub fn at(&self, message: usize) -> Option<&Arc<ConnectorRun>> {
        self.runs.get(&message)
    }
    /// Whether a run speaks for this message.
    pub fn contains(&self, message: usize) -> bool {
        self.members.contains(&message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn build(rows: &[Row]) -> Phases {
        collect(rows, 0, false)
    }
    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }
    fn tool() -> Row {
        row(
            "tool",
            &serde_json::to_string(&ToolCall::new("read", "Read")).unwrap(),
        )
    }
    #[test]
    fn empty_thoughts_are_invisible_and_do_not_split_calls() {
        let phases = build(&[
            row("user", "Check"),
            tool(),
            row("reasoning", " \n"),
            tool(),
        ]);
        assert!(phases.hidden.contains(&2));
        let group = phases.at(1).unwrap();
        assert_eq!(
            (group.start, group.last, group.steps, group.calls.len()),
            (1, 3, 2, 2)
        );
        assert_eq!(phases.at(3).unwrap().start, 1);
    }
    #[test]
    fn readable_thoughts_join_tools_and_prose_starts_another_phase() {
        let phases = build(&[
            row("user", "Check"),
            tool(),
            row("reasoning", "Check paths"),
            tool(),
            row("assistant", "Now test"),
            tool(),
        ]);
        let group = phases.at(2).unwrap();
        assert_eq!(
            (
                group.start,
                group.end,
                group.last,
                group.steps,
                group.calls.len()
            ),
            (1, 4, 3, 3, 2)
        );
        assert_eq!(phases.at(5).unwrap().start, 5);
    }
    #[test]
    fn initial_placeholder_is_replaced_by_prose_but_not_by_tools() {
        let phases = build(&[
            row("user", "Check"),
            row("reasoning", "Plan"),
            row("assistant", "Inspecting"),
            tool(),
        ]);
        assert!(phases.hidden.contains(&1));
        assert!(phases.at(1).is_none());
        let phases = build(&[row("user", "Check"), row("reasoning", "Plan"), tool()]);
        assert_eq!(phases.at(1).unwrap().steps, 2);
    }

    fn app(slug: &str, state: ToolState) -> Row {
        let mut call = ToolCall::new(slug, "connectors_execute");
        call.input = format!(r#"{{"tool_slug":"{slug}","arguments":{{"query":"invoice"}}}}"#);
        call.state = state;
        row("tool", &serde_json::to_string(&call).unwrap())
    }
    fn report(text: &str) -> Row {
        let note = Interjection {
            text: format!("<system-notice>\n{text}\n</system-notice>"),
            custom_type: "async-result".into(),
            severity: None,
        };
        row("interjection", &serde_json::to_string(&note).unwrap())
    }

    #[test]
    fn work_in_one_app_is_one_run_and_other_work_splits_it() {
        let phases = build(&[
            row("user", "Check mail"),
            app("GMAIL_FETCH_EMAILS", ToolState::Completed),
            row("reasoning", "Found it."),
            app("GMAIL_SEND_EMAIL", ToolState::Completed),
            tool(),
            app("GMAIL_FETCH_EMAILS", ToolState::Completed),
            app("SLACK_SEND_MESSAGE", ToolState::Completed),
        ]);
        let runs: Vec<_> = phases
            .runs
            .iter()
            .map(|run| (run.start, run.steps.len(), run.app().app_name.as_str()))
            .collect();
        assert_eq!(runs, [(1, 3, "Gmail"), (5, 1, "Gmail"), (6, 1, "Slack")]);
        // The thought went into the run; the read keeps a phase of its own.
        assert!(phases.at(2).is_none() && phases.at(1).is_none());
        assert_eq!(phases.at(4).unwrap().steps, 1);

        let merged = runs_by_app(phases.runs);
        assert_eq!(merged.len(), 2);
        assert_eq!((merged[0].start, merged[0].steps.len()), (1, 4));
        assert_eq!(merged[0].phrase(), "Searched mail and sent mail");
    }

    #[test]
    fn a_run_reports_what_is_in_flight_then_how_it_ended() {
        let state = |states: &[ToolState]| {
            let mut rows = vec![row("user", "Check mail")];
            rows.extend(
                states
                    .iter()
                    .map(|state| app("GMAIL_FETCH_EMAILS", state.clone())),
            );
            let run = build(&rows).runs.remove(0);
            (run.state(), run.phrase())
        };
        use ToolState::*;
        assert_eq!(
            state(&[Completed, Running]),
            (Running, "Searching mail".into())
        );
        assert_eq!(
            state(&[Completed, Failed]),
            (Failed, "Couldn't search mail".into())
        );
        // The agent tried again and got there.
        assert_eq!(
            state(&[Failed, Completed]),
            (Completed, "Searched mail".into())
        );
    }

    #[test]
    fn a_failed_job_stands_out_once_and_routine_ones_join_the_phase() {
        let running = "Background job cargo-test (cargo test) is still running. Its output matched /FAILED/:\nrunning";
        let failed = "Background job cargo-test (cargo test) has completed.\nResume your work using the result below.\nerror: no\n\nexit=101";
        let done = "Background job cargo-check (cargo check) has completed.\nResume your work using the result below.\nok\n\nexit=0";
        let phases = build(&[
            row("user", "Run the checks"),
            tool(),
            report(running),
            report(done),
            report(failed),
        ]);
        assert_eq!(phases.at(1).unwrap().steps, 3);
        assert!(phases.superseded.contains(&2) && !phases.superseded.contains(&3));
        assert!(phases.pinned.contains(&4) && phases.at(4).is_none());
        // Run again and it passed: the failure is history.
        let passed = failed.replace("exit=101", "exit=0");
        let phases = build(&[row("user", "Go"), report(failed), report(&passed)]);
        assert!(phases.pinned.is_empty() && phases.superseded.contains(&1));
    }

    #[test]
    fn incremental_groups_preserve_source_ids_and_ignore_older_payloads() {
        let phases = collect(
            &[
                row("user", "Earlier"),
                tool(),
                row("assistant", "Done"),
                row("user", "Current"),
                row("assistant", "Checking"),
                row("reasoning", "Compare paths"),
                tool(),
            ],
            5,
            false,
        );
        assert!(phases.at(1).is_none());
        let group = phases.at(5).unwrap();
        assert_eq!((group.start, group.last, group.steps), (5, 6, 2));
        assert!(!phases.hidden.contains(&5));
    }
}
