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
    members: Vec<usize>,
    summary: crate::activity::SummaryState,
}
impl Group {
    /// Source message rows that belong to this phase, in order.
    pub fn members(&self) -> &[usize] {
        &self.members
    }
    /// Current phase title and icon, from the incrementally kept counters.
    pub fn summary(&self, live: bool) -> (String, &'static str) {
        self.summary.finish(live)
    }
}
impl Phases {
    pub fn at(&self, message: usize) -> Option<&Group> {
        self.messages.get(&message).map(|&i| &self.groups[i])
    }
    /// The phase that ended at source row `end`, if any.
    pub fn group_ending_at(&self, end: usize) -> Option<&Group> {
        let ix = self.groups.partition_point(|group| group.end < end);
        self.groups.get(ix).filter(|group| group.end == end)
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
            let mut summary = crate::activity::SummaryState::default();
            for call in &group.calls {
                summary.add(&crate::activity::SummaryItem::from_call(call));
            }
            group.summary = summary;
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

/// The background job the message at `at` reports, when it reports one.
/// A long notice is split across source rows, so its text is joined first.
pub(crate) fn job_at(rows: &[Row], at: usize) -> Option<NoticeCard> {
    let row = rows.get(at)?;
    if row.role != "interjection" || !row.first {
        return None;
    }
    let text = message_text(rows, at);
    let note = serde_json::from_str::<Interjection>(&text).ok()?;
    (!note.is_hidden_marker())
        .then(|| note.card())
        .filter(NoticeCard::is_job)
}
/// Work a settled turn folds away: tools and background jobs.
pub(crate) fn any_work(rows: &[Row]) -> bool {
    (0..rows.len()).any(|at| rows[at].role == "tool" || job_at(rows, at).is_some())
}
/// Whether a later report in the same turn speaks for this job.
fn reported_again(rows: &[Row], at: usize, card: &NoticeCard) -> bool {
    if card.subject.is_none() {
        return false;
    }
    let end = (at + 1..rows.len())
        .find(|&i| rows[i].is_prompt())
        .unwrap_or(rows.len());
    (at + 1..end)
        .filter_map(|i| job_at(rows, i))
        .any(|later| later.subject == card.subject)
}

struct Collector {
    result: Phases,
    members: Vec<usize>,
    calls: Vec<ToolCall>,
    summary: crate::activity::SummaryState,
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
            let members = std::mem::take(&mut self.members);
            self.result.groups.push(Group {
                start,
                end,
                last,
                steps: members.len(),
                calls: std::mem::take(&mut self.calls),
                members,
                summary: std::mem::take(&mut self.summary),
            });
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
    let live_turn = streaming.then(|| rows.iter().rposition(Row::is_prompt).map_or(0, |i| i + 1));
    collect_with_live(rows, facts, from, live_turn)
}

/// [`collect_with_facts`] with an explicit live-turn boundary, so a prefix
/// scan sees the same live turn as the full source it will be extended with.
fn collect_with_live(
    rows: &[Row],
    facts: &[Option<Arc<super::ToolFacts>>],
    from: usize,
    live_turn: Option<usize>,
) -> Phases {
    let mut work = Collector {
        result: Phases::default(),
        members: Vec::new(),
        calls: Vec::new(),
        summary: crate::activity::SummaryState::default(),
        run_open: false,
    };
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
        } else if let Some(card) = job_at(rows, at) {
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
            work.summary.add(&facts.summary);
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

fn last_message_start(rows: &[Row]) -> usize {
    rows.iter().rposition(|row| row.first).unwrap_or(0)
}

/// The collector's `leading` state after scanning `rows`.
fn leading_after(rows: &[Row], facts: &[Option<Arc<super::ToolFacts>>]) -> bool {
    let mut leading = true;
    let mut at = 0;
    while at < rows.len() {
        let end = message_end(rows, at);
        let role = rows[at].role.as_str();
        let readable = rows[at..end].iter().any(|row| !row.text.trim().is_empty());
        if matches!(role, "reasoning" | "assistant") && !readable {
            // Hidden placeholder: no state change.
        } else if role == "reasoning" {
            // Thought member: no state change.
        } else if job_at(rows, at).is_some() {
            leading = false;
        } else if role == "tool" && facts.get(at).is_some_and(|facts| facts.is_some()) {
            // Tool members, standalone panels, connectors and compactions keep
            // the collector's leading flag.
        } else if matches!(role, "visual" | "artifact") {
            // Visuals and artifacts pass through without closing a phase.
        } else if rows[at].is_prompt() {
            leading = true;
        } else if role != "system" {
            leading = false;
        }
        at = end;
    }
    leading
}

struct GroupUndo {
    index: usize,
    end: usize,
    last: usize,
    steps: usize,
    calls_len: usize,
    members_len: usize,
}

struct TailUndo {
    groups_len: usize,
    extended: Option<GroupUndo>,
    summary: Option<crate::activity::SummaryUndo>,
    messages: Vec<usize>,
    hidden: Vec<usize>,
    leading: bool,
    open: Option<usize>,
}

/// Web-card tools are drawn outside their work phase, so take them out of the
/// phase once the card shows them.
fn absorb_web_cards(result: &mut Phases, facts: &[Option<Arc<super::ToolFacts>>], from: usize) {
    for (at, facts) in facts.iter().enumerate().skip(from) {
        if let Some(facts) = facts.as_deref().filter(|facts| facts.is_web_card()) {
            result.absorb(at, &facts.call.id);
        }
    }
}
/// Phase state for the whole source, updated incrementally when a patch only
/// touches the tail so a burst of tool rows does not rescan the whole turn.
pub(crate) struct Activity {
    result: Phases,
    shown: ShownRuns,
    streaming: bool,
    leading: bool,
    open: Option<usize>,
    tail_start: usize,
    undo: Option<TailUndo>,
}

impl Activity {
    pub(crate) fn build(
        rows: &[Row],
        facts: &[Option<Arc<super::ToolFacts>>],
        streaming: bool,
    ) -> Self {
        let live_turn =
            streaming.then(|| rows.iter().rposition(Row::is_prompt).map_or(0, |i| i + 1));
        let last_start = last_message_start(rows);
        let result = collect_with_live(&rows[..last_start], facts, 0, live_turn);
        let leading = leading_after(&rows[..last_start], facts);
        let open = result
            .groups
            .last()
            .is_some_and(|group| group.end == last_start)
            .then(|| result.groups.len() - 1);
        let mut activity = Self {
            result,
            shown: ShownRuns::default(),
            streaming,
            leading,
            open,
            tail_start: last_start,
            undo: None,
        };
        if last_start < rows.len() {
            let mut undo = activity.begin_undo();
            if activity.process(
                rows,
                facts,
                last_start,
                rows.len(),
                live_turn,
                Some(&mut undo),
            ) {
                activity.undo = Some(undo);
                if let Some(group) = activity.open {
                    activity.result.groups[group].end = rows.len();
                }
                activity.shown = ShownRuns::new(activity.result.runs.clone());
                absorb_web_cards(&mut activity.result, facts, 0);
                return activity;
            }
        }
        // Unsupported tail (pinned panel, connector, job, leading thoughts):
        // fall back to the full collector without incremental tail state.
        let mut result = collect_with_live(rows, facts, 0, live_turn);
        absorb_web_cards(&mut result, facts, 0);
        let leading = leading_after(rows, facts);
        let open = result
            .groups
            .last()
            .is_some_and(|group| group.end == rows.len())
            .then(|| result.groups.len() - 1);
        let shown = ShownRuns::new(result.runs.clone());
        Self {
            result,
            shown,
            streaming,
            leading,
            open,
            tail_start: rows.len(),
            undo: None,
        }
    }

    /// Update for a source patch. Returns `true` only when the patch stayed in
    /// the supported tail and the cached state matches a fresh scan; callers
    /// rebuild the activity with [`Self::build`] otherwise.
    pub(crate) fn sync(
        &mut self,
        rows: &[Row],
        facts: &[Option<Arc<super::ToolFacts>>],
        streaming: bool,
        first_changed: usize,
        old_len: usize,
    ) -> bool {
        if streaming != self.streaming
            || old_len < self.tail_start
            || first_changed < self.tail_start
            || rows.len() < self.tail_start
        {
            return false;
        }
        // A new prompt moves the live turn boundary, which can reclassify
        // earlier Agent-panel rows; rebuild from scratch in that case.
        if first_changed < rows.len() && rows[first_changed..].iter().any(Row::is_prompt) {
            return false;
        }
        self.restore_tail();
        let live_turn =
            streaming.then(|| rows.iter().rposition(Row::is_prompt).map_or(0, |i| i + 1));
        let last_start = last_message_start(rows);
        if last_start < self.tail_start {
            return false;
        }
        let mut at = self.tail_start;
        while at < last_start {
            let end = message_end(rows, at);
            if !self.process(rows, facts, at, end, live_turn, None) {
                return false;
            }
            at = end;
        }
        self.tail_start = last_start;
        if last_start < rows.len() {
            let mut undo = self.begin_undo();
            if !self.process(
                rows,
                facts,
                last_start,
                rows.len(),
                live_turn,
                Some(&mut undo),
            ) {
                return false;
            }
            self.undo = Some(undo);
        } else {
            self.undo = None;
            self.tail_start = rows.len();
        }
        if let Some(group) = self.open {
            self.result.groups[group].end = rows.len();
        }
        absorb_web_cards(&mut self.result, facts, first_changed);
        true
    }

    pub(crate) fn phases(&self) -> &Phases {
        &self.result
    }

    pub(crate) fn shown_runs(&self) -> &ShownRuns {
        &self.shown
    }

    fn begin_undo(&self) -> TailUndo {
        TailUndo {
            groups_len: self.result.groups.len(),
            extended: self.open.map(|index| {
                let group = &self.result.groups[index];
                GroupUndo {
                    index,
                    end: group.end,
                    last: group.last,
                    steps: group.steps,
                    calls_len: group.calls.len(),
                    members_len: group.members.len(),
                }
            }),
            summary: None,
            messages: Vec::new(),
            hidden: Vec::new(),
            leading: self.leading,
            open: self.open,
        }
    }

    fn restore_tail(&mut self) {
        let Some(undo) = self.undo.take() else {
            return;
        };
        for at in undo.messages {
            self.result.messages.remove(&at);
        }
        for at in undo.hidden {
            self.result.hidden.remove(&at);
        }
        self.result.groups.truncate(undo.groups_len);
        if let Some(ext) = undo.extended
            && let Some(group) = self.result.groups.get_mut(ext.index)
        {
            group.end = ext.end;
            group.last = ext.last;
            group.steps = ext.steps;
            group.calls.truncate(ext.calls_len);
            group.members.truncate(ext.members_len);
            if let Some(summary) = undo.summary {
                group.summary.rollback(summary);
            }
        }
        self.leading = undo.leading;
        self.open = undo.open;
    }

    fn push_member(
        &mut self,
        at: usize,
        end: usize,
        facts: Option<&super::ToolFacts>,
        undo: Option<&mut TailUndo>,
    ) {
        if let Some(group) = self.open {
            let entry = &mut self.result.groups[group];
            entry.members.push(at);
            entry.last = at;
            entry.steps = entry.members.len();
            entry.end = end;
            let mut summary = None;
            if let Some(facts) = facts {
                entry.calls.push(trimmed_call(&facts.call));
                summary = Some(entry.summary.add(&facts.summary));
            }
            self.result.messages.insert(at, group);
            if let Some(undo) = undo {
                undo.messages.push(at);
                undo.summary = summary;
            }
        } else {
            let group = self.result.groups.len();
            let mut entry = Group {
                start: at,
                end,
                last: at,
                steps: 1,
                calls: Vec::new(),
                members: vec![at],
                summary: crate::activity::SummaryState::default(),
            };
            if let Some(facts) = facts {
                entry.calls.push(trimmed_call(&facts.call));
                entry.summary.add(&facts.summary);
            }
            self.result.groups.push(entry);
            self.result.messages.insert(at, group);
            self.open = Some(group);
            if let Some(undo) = undo {
                undo.messages.push(at);
            }
        }
    }

    fn flush(&mut self, at: usize) {
        if let Some(group) = self.open.take() {
            self.result.groups[group].end = at;
        }
    }

    /// Process one message with the same rules as the full collector. Returns
    /// `false` when the message needs the full collector (pinned panels,
    /// connectors, compactions, background jobs or leading-thought hiding).
    fn process(
        &mut self,
        rows: &[Row],
        facts: &[Option<Arc<super::ToolFacts>>],
        at: usize,
        end: usize,
        live_turn: Option<usize>,
        undo: Option<&mut TailUndo>,
    ) -> bool {
        let role = rows[at].role.as_str();
        let readable = rows[at..end].iter().any(|row| !row.text.trim().is_empty());
        if matches!(role, "reasoning" | "assistant") && !readable {
            self.result.hidden.insert(at);
            if let Some(undo) = undo {
                undo.hidden.push(at);
            }
            return true;
        }
        if role == "reasoning" {
            self.push_member(at, end, None, undo);
            return true;
        }
        if job_at(rows, at).is_some() {
            return false;
        }
        if role == "tool"
            && let Some(facts) = facts.get(at).and_then(|facts| facts.as_deref())
        {
            let standalone = match facts.panel {
                Some(Panel::Agent(_))
                    if live_turn.is_some_and(|turn| at >= turn)
                        || matches!(facts.call.state, ToolState::Failed | ToolState::Cancelled) =>
                {
                    true
                }
                Some(Panel::Tasks(_)) => true,
                _ => false,
            };
            if standalone {
                return false;
            }
            if facts.panel.is_none() && facts.connector.is_some() {
                return false;
            }
            if facts.call.is_milestone() {
                return false;
            }
            self.push_member(at, end, Some(facts), undo);
            return true;
        }
        if matches!(role, "visual" | "artifact") {
            return true;
        }
        if role == "assistant"
            && self.leading
            && self
                .open
                .is_some_and(|group| self.result.groups[group].calls.is_empty())
        {
            return false;
        }
        self.flush(at);
        if rows[at].is_prompt() {
            self.leading = true;
        } else if role != "system" {
            self.leading = false;
        }
        true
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
        // Every job report keeps its own card outside the tool phase.
        assert_eq!(phases.at(1).unwrap().steps, 1);
        for at in [2, 3, 4] {
            assert!(
                phases.pinned.contains(&at) && phases.at(at).is_none(),
                "job report {at} keeps its own card"
            );
        }
        assert!(phases.superseded.contains(&2) && !phases.superseded.contains(&3));
        // Run again and it passed: the failed report is history, not the pass.
        let passed = failed.replace("exit=101", "exit=0");
        let phases = build(&[row("user", "Go"), report(failed), report(&passed)]);
        assert!(
            phases.pinned.contains(&1)
                && phases.pinned.contains(&2)
                && phases.superseded.contains(&1)
                && !phases.superseded.contains(&2)
        );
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

    fn cache_facts(rows: &[Row]) -> Vec<Option<Arc<super::super::ToolFacts>>> {
        super::super::tool_facts_for(rows)
    }

    fn assert_cache_matches_full(
        activity: &Activity,
        rows: &[Row],
        facts: &[Option<Arc<super::super::ToolFacts>>],
        streaming: bool,
        context: &str,
    ) {
        let full = collect_with_facts(rows, facts, 0, streaming);
        let got = activity.phases();
        assert_eq!(got.groups.len(), full.groups.len(), "{context}: groups");
        for (a, b) in got.groups.iter().zip(&full.groups) {
            assert_eq!(
                (a.start, a.end, a.last, a.steps),
                (b.start, b.end, b.last, b.steps),
                "{context}: group bounds"
            );
            assert_eq!(a.members, b.members, "{context}: members");
            assert_eq!(a.calls.len(), b.calls.len(), "{context}: calls");
            for (x, y) in a.calls.iter().zip(&b.calls) {
                assert_eq!(
                    (&x.id, &x.name, &x.state),
                    (&y.id, &y.name, &y.state),
                    "{context}: call"
                );
            }
        }
        assert_eq!(got.messages, full.messages, "{context}: messages");
        assert_eq!(got.hidden, full.hidden, "{context}: hidden");
        assert_eq!(got.pinned, full.pinned, "{context}: pinned");
        assert_eq!(got.superseded, full.superseded, "{context}: superseded");
        assert_eq!(got.runs.len(), full.runs.len(), "{context}: runs");
        let runs = activity.shown_runs();
        for run in &full.runs {
            assert!(
                runs.at(run.start).is_some(),
                "{context}: run row {}",
                run.start
            );
            for step in &run.steps {
                assert!(
                    runs.contains(step.at()),
                    "{context}: run member {}",
                    step.at()
                );
            }
        }
    }

    fn bash(i: usize, state: ToolState, output: &str) -> Row {
        let mut call = ToolCall::new(&format!("call-{i}"), "Bash");
        call.input = format!(r#"{{"command":"cargo check --step {i}"}}"#);
        call.output = output.to_owned();
        call.state = state;
        row("tool", &serde_json::to_string(&call).unwrap())
    }

    #[test]
    fn incremental_activity_tracks_tool_burst_and_completion() {
        let mut rows = vec![row("user", "Run the checks")];
        let mut facts = cache_facts(&rows);
        let mut activity = Activity::build(&rows, &facts, true);
        assert_cache_matches_full(&activity, &rows, &facts, true, "prompt");
        for i in 0..24 {
            let at = rows.len();
            rows.push(bash(i, ToolState::Running, ""));
            facts = cache_facts(&rows);
            assert!(
                activity.sync(&rows, &facts, true, at, at),
                "append {i} stays incremental"
            );
            assert_cache_matches_full(&activity, &rows, &facts, true, "append");
            rows[at] = bash(i, ToolState::Completed, &"line\n".repeat(64));
            facts = cache_facts(&rows);
            assert!(
                activity.sync(&rows, &facts, true, at, at + 1),
                "completion {i} stays incremental"
            );
            assert_cache_matches_full(&activity, &rows, &facts, true, "complete");
        }
        let at = rows.len();
        rows.push(row("reasoning", "Checking the logs"));
        facts = cache_facts(&rows);
        assert!(activity.sync(&rows, &facts, true, at, at));
        assert_cache_matches_full(&activity, &rows, &facts, true, "reasoning");
        let at = rows.len();
        rows.push(row("assistant", "The checks "));
        facts = cache_facts(&rows);
        assert!(activity.sync(&rows, &facts, true, at, at));
        assert_cache_matches_full(&activity, &rows, &facts, true, "assistant start");
        rows[at].text.push_str("finished.");
        assert!(activity.sync(&rows, &facts, true, at, at + 1));
        assert_cache_matches_full(&activity, &rows, &facts, true, "assistant delta");
        rows.push(Row {
            role: "assistant".into(),
            text: " Done.".into(),
            first: false,
            sent_at: None,
        });
        assert!(activity.sync(&rows, &facts, true, at + 1, at + 1));
        assert_cache_matches_full(&activity, &rows, &facts, true, "assistant continuation");
        // A new prompt moves the live turn boundary and needs a fresh scan.
        let at = rows.len();
        rows.push(row("user", "Next"));
        facts = cache_facts(&rows);
        assert!(!activity.sync(&rows, &facts, true, at, at));
        let rebuilt = Activity::build(&rows, &facts, true);
        assert_cache_matches_full(&rebuilt, &rows, &facts, true, "prompt rebuild");
    }

    #[test]
    fn incremental_activity_handles_empty_prose_visuals_and_fallbacks() {
        let mut rows = vec![row("user", "Check")];
        let mut facts = cache_facts(&rows);
        let mut activity = Activity::build(&rows, &facts, true);
        // Empty assistant placeholder and visual rows do not close the phase.
        let at = rows.len();
        rows.push(row("assistant", ""));
        facts = cache_facts(&rows);
        assert!(activity.sync(&rows, &facts, true, at, at));
        assert_cache_matches_full(&activity, &rows, &facts, true, "empty placeholder");
        let at = rows.len();
        rows.push(row(
            "tool",
            &serde_json::to_string(&ToolCall::new("call-a", "Bash")).unwrap(),
        ));
        facts = cache_facts(&rows);
        assert!(activity.sync(&rows, &facts, true, at, at));
        assert_cache_matches_full(&activity, &rows, &facts, true, "tool after placeholder");
        let at = rows.len();
        let document = native_code_core::visual::VisualDocument {
            id: "visual-1".into(),
            title: "Chart".into(),
            source: "()".into(),
            removed: false,
        };
        rows.push(row("visual", &serde_json::to_string(&document).unwrap()));
        facts = cache_facts(&rows);
        assert!(activity.sync(&rows, &facts, true, at, at));
        assert_cache_matches_full(&activity, &rows, &facts, true, "visual");
        // A compaction tool is flushed as its own phase by the full collector.
        let at = rows.len();
        let mut compaction = ToolCall::new("call-compact", "contextCompaction");
        compaction.state = ToolState::Completed;
        rows.push(row("tool", &serde_json::to_string(&compaction).unwrap()));
        facts = cache_facts(&rows);
        assert!(!activity.sync(&rows, &facts, true, at, at));
        let rebuilt = Activity::build(&rows, &facts, true);
        assert_cache_matches_full(&rebuilt, &rows, &facts, true, "compaction rebuild");
    }
}
