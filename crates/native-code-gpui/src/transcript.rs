mod activity_panel;
mod activity_row;
mod artifact_rows;
pub(crate) use artifact_rows::OpenArtifact;
mod chat_actions;
pub(crate) use chat_actions::ChatMetaChanged;
#[cfg(test)]
mod activity_tests;
pub(crate) mod attachments;
pub(crate) mod burst;
mod connectors;
pub(crate) mod dates;
#[cfg(test)]
mod dedupe_tests;
mod drafts;
#[cfg(test)]
mod follow_tests;
pub(crate) mod git_turns;
mod history;
pub(crate) use history::{HistoryPager, PreparedHistory};
mod bot_divider;
pub(crate) mod job_card;
mod links;
mod live_phase;
mod mascot;
mod measurements;
mod notices;
mod outline;
#[cfg(test)]
mod perf_probes;
mod perf_scroll;
pub(crate) mod phases;
mod progress;
mod provider_switch;
mod remote_plans;
pub(crate) mod selection;
pub(crate) mod tasks;
mod tools;
mod user_links;
mod visuals;
#[cfg(test)]
pub(crate) use visuals::placements;

use crate::markdown_model::MarkdownParser;
use crate::popover::{Anchor, AnchorSlot, Side, popover};
use crate::response_actions::{self, Request as ResponseRequest};
use crate::syntax::{HighlightRequest, HighlightedDocument};
use crate::{
    markdown::{self, Fence, MarkdownRow, Part},
    reveal::{Disclosure, Motion, PacedText},
    theme::*,
};
use gpui::{
    AvailableSpace, Bounds, ClipboardItem, Context, Entity, FollowMode, ListAlignment, ListOffset,
    ListState, Pixels, Role, SharedString, StyleRefinement, Window, canvas, div, list, prelude::*,
    px, rgb, size,
};
use native_code_core::tool::{ImageStep, ToolCall, ToolState, WebStep, tasks::Panel};

/// Profiling baseline switch: `NATIVE_CODE_PERF_BOT_FULL=1` forces Bot chats
/// down the full-turn rebuild path to compare against the incremental one.
#[cfg(debug_assertions)]
fn perf_bot_full() -> bool {
    static FULL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FULL.get_or_init(|| std::env::var_os("NATIVE_CODE_PERF_BOT_FULL").is_some())
}

/// Parses a tool row's JSON and counts the read in the frame stats, so work
/// that re-reads rows on every update shows up as `transcript:tool_parse`.
pub(super) fn parse_tool(text: &str) -> Option<ToolCall> {
    gpui::frame_stats::count("transcript:tool_parse");
    serde_json::from_str::<ToolCall>(text).ok()
}

/// Facts read once from a tool message's JSON and reused by every rebuild,
/// phase scan, activity panel and card instead of parsing the payload again.
pub(crate) struct ToolFacts {
    pub call: Arc<ToolCall>,
    pub summary: crate::activity::SummaryItem,
    pub panel: Option<Panel>,
    pub web_step: Option<WebStep>,
    pub web_search: Option<Arc<tools::web::WebSearchFacts>>,
    pub image_step: Option<ImageStep>,
    /// The background job this call started, when it was sent there.
    pub job: Option<Arc<native_code_core::transcript::JobLaunch>>,
    pub connector: Option<native_code_core::tool::ConnectorPresentation>,
    pub failed: bool,
    /// Session receipts of an app call: `(is_sessions_start, session_id)`.
    pub launches: Vec<(bool, i64)>,
}

impl ToolFacts {
    fn parse(text: &str) -> Option<Self> {
        let call = parse_tool(text)?;
        let panel = call.panel();
        let web_step = call.web_step();
        let web_search = (web_step == Some(WebStep::Search))
            .then(|| Arc::new(tools::web::WebSearchFacts::read(&call)));
        let image_step = call.image_step();
        let job = native_code_core::transcript::JobLaunch::read(&call).map(Arc::new);
        let connector = call.connector();
        let failed = call.state == ToolState::Failed;
        let launches = native_code_core::bot::work::app_session_receipts(&call)
            .into_iter()
            .filter_map(|(action, result)| {
                let id = result["sessionId"]
                    .as_i64()
                    .or_else(|| native_code_core::bot::work::session_handle(&result["sessionId"]))
                    .or_else(|| native_code_core::bot::work::session_handle(&result["id"]))
                    .or_else(|| {
                        (result["submitted"] == true)
                            .then(|| {
                                native_code_core::bot::work::session_handle(&result["sessionId"])
                            })
                            .flatten()
                    });
                id.map(|id| (action == "sessions.start", id))
            })
            .collect();
        let summary = crate::activity::SummaryItem::from_call(&call);
        Some(Self {
            call: Arc::new(call),
            summary,
            panel,
            web_step,
            web_search,
            image_step,
            job,
            connector,
            failed,
            launches,
        })
    }

    pub(super) fn is_agent_panel(&self) -> bool {
        matches!(self.panel, Some(Panel::Agent(_)))
    }

    pub(super) fn is_image_card(&self) -> bool {
        matches!(self.image_step, Some(ImageStep::Generate | ImageStep::Edit))
    }

    pub(super) fn is_web_card(&self) -> bool {
        self.web_step.is_some()
    }

    pub(super) fn is_failed_plain(&self) -> bool {
        self.failed && self.connector.is_none() && self.panel.is_none()
    }
}

/// Facts for every tool message in `rows`, aligned row for row: `Some` at a
/// tool message's first row, `None` elsewhere.
pub(super) fn tool_facts_for(rows: &[Row]) -> Vec<Option<Arc<ToolFacts>>> {
    let mut facts = vec![None; rows.len()];
    let mut at = 0;
    while at < rows.len() {
        let mut end = at + 1;
        while end < rows.len() && !rows[end].first {
            end += 1;
        }
        if rows[at].first && rows[at].role == "tool" {
            let facts_at = if end == at + 1 {
                ToolFacts::parse(&rows[at].text)
            } else {
                let text: String = rows[at..end].iter().map(|r| r.text.as_str()).collect();
                ToolFacts::parse(&text)
            };
            facts[at] = facts_at.map(Arc::new);
        }
        at = end;
    }
    facts
}
use native_code_core::transcript::Row;
use native_code_core::user_links::{UserMessageLink, parse_user_message_link};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Instant,
};
/// Animates the transcript on the first display frame at or after `due`.
fn motion_frame(view: gpui::WeakEntity<TranscriptView>, due: Option<Instant>, window: &Window) {
    window.on_next_frame(move |window, cx| {
        if due.is_some_and(|due| Instant::now() < due) {
            motion_frame(view, due, window);
        } else {
            let _ = view.update(cx, |this, cx| this.animate_frame(cx));
        }
    });
}

/// Where a launched session stands, for its card in the chat.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct LaunchView {
    pub title: String,
    /// working, input, draft, failed, stopped, unavailable or done.
    pub state: &'static str,
    pub harness: String,
    pub cwd: String,
    pub model: String,
    /// When the launched turn started (Unix ms), for the live elapsed label.
    pub started_at: Option<u64>,
    /// How long the settled turn took, when known.
    pub duration_ms: Option<u64>,
    /// Failure or waiting detail shown under the status row.
    pub error: Option<String>,
    /// The Bot that started the thread, when a Bot chat renders the card.
    pub bot_name: Option<String>,
    pub bot_mascot: Option<String>,
    pub bot_color: Option<u32>,
}
/// A message the Bot has not taken yet, shown where it will land.
#[derive(Clone, PartialEq)]
pub(crate) struct PendingMessage {
    pub id: String,
    pub text: SharedString,
    pub error: Option<String>,
    pub sent_at: Option<u64>,
    pub attachments: Vec<std::path::PathBuf>,
    pub mode: native_code_core::delivery::SendMode,
    pub delivery: native_code_core::delivery::DeliveryStatus,
}
impl Default for PendingMessage {
    fn default() -> Self {
        Self {
            id: String::new(),
            text: SharedString::default(),
            error: None,
            sent_at: None,
            attachments: Vec::new(),
            mode: native_code_core::delivery::SendMode::Queue,
            delivery: native_code_core::delivery::DeliveryStatus::Queued,
        }
    }
}
struct TakenMessage {
    text: SharedString,
    removed_at: Instant,
    entrance: Option<Instant>,
}
/// Entrance and status-change clocks for one delegation card. Keyed by the
/// persisted card id so repaints and streaming patches never restart it.
struct DelegationCardState {
    born: Instant,
    status: String,
    status_born: Option<Instant>,
}
impl DelegationCardState {
    fn entered_at(&self, now: Instant) -> f32 {
        (now.saturating_duration_since(self.born).as_secs_f32()
            / crate::bots::cards::DELEGATION_ENTER_SECS)
            .clamp(0., 1.)
    }
    fn status_at(&self, now: Instant) -> Option<f32> {
        self.status_born.map(|born| {
            (now.saturating_duration_since(born).as_secs_f32()
                / crate::bots::cards::DELEGATION_STATUS_SECS)
                .clamp(0., 1.)
        })
    }
    fn animating_at(&self, now: Instant) -> bool {
        self.entered_at(now) < 1. || self.status_at(now).is_some_and(|t| t < 1.)
    }
}
pub(crate) enum BotResponseAction {
    Quote {
        text: String,
        window: gpui::AnyWindowHandle,
    },
    /// Retry or discard a message that was not sent.
    Queue { id: String, remove: bool },
}
impl gpui::EventEmitter<BotResponseAction> for TranscriptView {}

fn work_title(model: Option<&str>, elapsed_ms: Option<u64>, live: bool) -> String {
    let model = model.map(str::trim).filter(|model| !model.is_empty());
    let verb = match (live, model.is_some()) {
        (true, true) => "working",
        (true, false) => "Working",
        (false, true) => "worked",
        (false, false) => "Worked",
    };
    let title = model.map_or_else(|| verb.to_owned(), |model| format!("{model} {verb}"));
    let Some(ms) = elapsed_ms else {
        return if live { format!("{title}…") } else { title };
    };
    let seconds = ms.saturating_add(500).saturating_div(1000).max(1);
    let duration = if seconds < 60 {
        format!("{seconds}s")
    } else if seconds % 60 == 0 {
        format!("{}m", seconds / 60)
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    };
    format!("{title} for {duration}")
}

struct Message {
    start: usize,
    display_start: usize,
    role: String,
    parser: MarkdownParser,
    markdown_blocks: Vec<RenderedBlock>,
    under_line: bool,
    /// The turn this message belongs to, as `Body::Actions` numbers it.
    turn: usize,
    attachments: Arc<[attachments::Attachment]>,
    /// A user message's displayed chunks and attachments, which its cached
    /// bubble width depends on.
    prompt_fingerprint: u64,
    /// parseUserMessageLink: the prompt's first web link, with the index of
    /// the text chunk that holds it.
    user_link: Option<(usize, Arc<UserMessageLink>)>,
}
struct RenderedBlock {
    source: Arc<crate::markdown_model::TopBlock>,
    rows: Vec<Arc<MarkdownRow>>,
    words: usize,
}
#[derive(Clone)]
enum Body {
    RemotePlan(crate::conversation::remote_plans::Plan),
    SavedDraft,
    Markdown(Arc<MarkdownRow>),
    /// A dithered break between text replies in one Bot turn.
    BotDivider,
    Visual(Arc<native_code_core::visual::VisualDocument>),
    Artifact(Arc<native_code_core::artifacts::ArtifactCardRef>),
    Plain(SharedString),
    Interjection(native_code_core::transcript::Interjection),
    BotCard(serde_json::Value),
    /// A queued message's bubble, by its index in `pending`.
    Pending(usize),
    /// LaunchedSessionCard for a session the run started.
    Launch(i64),
    /// A commit pill turn's status line, then its card.
    GitAction(Arc<git_turns::GitCard>),
    Tool {
        call: Arc<ToolCall>,
        group: Option<usize>,
        tail: bool,
        /// Its phase is still the live end of the turn.
        live: bool,
        /// Consecutive web searches grouped into one collapsible card.
        web_group: Option<Arc<tools::web::WebSearchSummary>>,
    },
    Phase {
        title: String,
        group: usize,
        icon: &'static str,
        active: bool,
        /// Reasoning and tool rows folded under this header.
        steps: usize,
        /// Steps that already finished out of `steps`.
        done: usize,
        /// Steps that ended in failure or cancellation.
        failed: usize,
    },
    /// Consecutive work in one connected app.
    Connector(Arc<phases::ConnectorRun>),
    /// A background job's report card.
    Job {
        note: native_code_core::transcript::Interjection,
        origin: Option<Arc<job_card::JobOrigin>>,
    },
    /// A background task the provider yielded while it still runs.
    RunningJob(usize),
    WorkLine {
        turn: usize,
        expandable: bool,
        /// Folded steps that failed, so a closed fold still says so.
        failed: usize,
    },
    Reasoning,
    Actions {
        turn: usize,
        complete: bool,
    },
    /// A Bot turn group's progress notes, in one row.
    Progress {
        turn: usize,
    },
    /// The running step of a live Bot turn, until its panel is opened.
    LiveStep {
        turn: usize,
    },
    /// A Bot turn's expanded inline activity panel.
    Activity {
        turn: usize,
    },
}
/// One row under the pointer: its turn, its message, whether it is a prompt
/// and whether it owns the message's decorations. Entering the next row can
/// arrive before leaving the last, so keeping every hovered row makes a message
/// stay hovered while any of its rows is.
#[derive(Clone, Copy)]
struct HoveredRow {
    turn: usize,
    message: usize,
    prompt: bool,
    decorated: bool,
}
#[derive(Clone)]
struct UiRow {
    key: (usize, usize),
    body: Body,
    message: usize,
    first: bool,
    last: bool,
    work: bool,
    work_tail: bool,
    /// Reasoning headers and their expanded Markdown share the tool phase.
    thought_phase: Option<(usize, bool)>,
}
impl UiRow {
    fn phase_group(&self) -> Option<usize> {
        self.thought_phase
            .map(|(group, _)| group)
            .or(match self.body {
                Body::Tool { group, .. } => group,
                _ => None,
            })
    }
    fn in_phase(&self) -> bool {
        self.phase_group().is_some()
    }
}
/// The web searches one card stands for, by the row that shows it, and the
/// row each grouped search is shown on.
#[derive(Default)]
struct WebSearchGroups {
    cards: HashMap<usize, Arc<tools::web::WebSearchSummary>>,
    shown_at: HashMap<usize, usize>,
}
impl WebSearchGroups {
    /// Adds one turn's searches. Those with nothing readable between them
    /// share a card (`None` marks where something is), and asking for the
    /// same page again counts on the card that already has it.
    fn add_turn(&mut self, steps: &[Option<tools::web::WebSearchItem>]) {
        let mut groups: Vec<Vec<tools::web::WebSearchItem>> = Vec::new();
        let mut asked: HashMap<&str, usize> = HashMap::new();
        let mut open = false;
        for step in steps {
            let Some(item) = step else {
                open = false;
                continue;
            };
            let group = *asked.entry(item.page()).or_insert_with(|| {
                if !open {
                    groups.push(Vec::new());
                    open = true;
                }
                groups.len() - 1
            });
            groups[group].push(item.clone());
        }
        for group in groups.iter().filter(|group| group.len() > 1) {
            let card = group[0].at;
            self.shown_at
                .extend(group.iter().map(|item| (item.at, card)));
            self.cards.insert(
                card,
                Arc::new(tools::web::WebSearchSummary::from_items(group)),
            );
        }
    }
    /// Whether another row's card already stands for this search.
    fn absorbed(&self, at: usize) -> bool {
        self.shown_at.get(&at).is_some_and(|card| *card != at)
    }
}

const TOP_INSET: f32 = 20.;
// Saved drafts are presentation rows, outside the provider transcript.
const SAVED_DRAFT_START: usize = usize::MAX - 1;
const BOTTOM_INSET: f32 = 40.;
#[cfg(target_os = "macos")]
const TOP_FADE: f32 = 24.;
/// AgentTranscript.tsx's user bubble: `text-sm`, `max-w-[36rem]` and `px-3`.
/// Measurement, line counting and render share these.
const PROMPT_TEXT_SIZE: Pixels = px(14.);
const PROMPT_BUBBLE_MAX: Pixels = px(576.);
/// Horizontal padding on both sides together.
const PROMPT_PAD_X: Pixels = px(24.);
/// Text width that leaves room for "Show less" on a blank last chunk.
const PROMPT_DISCLOSURE_MIN: Pixels = px(72.);
/// `.turn-actions-hover`'s 120ms opacity transition, in seconds.
const HOVER_FADE: f32 = 0.12;

/// useBottomChatMotion's follow: the list keeps its real position at the end
/// while the painted chat eases into it, so a sent message or a streamed reply
/// glides up instead of jumping.
#[derive(Default)]
struct Follow {
    offset: f32,
    velocity: f32,
    growth: f32,
    /// Growth since the spring last stepped, the feed-forward's sample.
    grown: f32,
    measured: Option<FollowMeasure>,
    last_frame: Option<Instant>,
    #[cfg(test)]
    frame_elapsed: Option<f32>,
    last_step: Option<Instant>,
    settled_at: Option<Instant>,
    /// Growth keeps easing this long after a reply ends.
    until: Option<Instant>,
}
/// Units are px per 60fps frame, as in useBottomChatMotion.ts.
const SPRING_FRAME: f32 = 1000. / 60.;
/// Row motion redraws the whole transcript, so it runs at no more than 60fps
/// even on 120Hz displays; the slack keeps a 60Hz display at its full rate.
const MOTION_FRAME: std::time::Duration = std::time::Duration::from_millis(15);
/// Bot replies can appear together; keep their glide below 1080px/second.
const CHAT_FOLLOW_MAX_SPEED: f32 = 18.;
/// Steady frames only measure the tail. A large reveal measures its full
/// new distance once before handing over to this bounded window.
const FOLLOW_ROWS: usize = 80;

struct FollowMeasure {
    viewport: gpui::Size<Pixels>,
    bottom: Pixels,
    window_size: gpui::Size<Pixels>,
    rows: Vec<((usize, usize), f32)>,
    /// Regular chats fill the space below an anchored prompt before scrolling.
    footer: f32,
    /// A top-aligned chat that fits the viewport has no scroll distance yet.
    slack: f32,
}
impl FollowMeasure {
    fn resized_from(&self, previous: &Self) -> bool {
        self.viewport.width != previous.viewport.width || self.window_size != previous.window_size
    }
    /// Compare the suffix below a surviving row, like React's connected anchor.
    /// The composer's height moves that anchor too. Window resizing and changes
    /// to wrapping start a fresh baseline; internal vertical layout joins the glide.
    fn shift_from(&self, previous: &Self) -> f32 {
        if self.resized_from(previous) {
            return 0.;
        }
        let common = self.rows.iter().enumerate().find_map(|(next, (key, _))| {
            previous
                .rows
                .iter()
                .position(|(old, _)| old == key)
                .map(|old| (next, old))
        });
        let (next, old) = match common {
            Some(indices) => indices,
            None if self.rows.is_empty() || previous.rows.is_empty() => (0, 0),
            None => return 0.,
        };
        self.rows[next..]
            .iter()
            .map(|(_, height)| height)
            .sum::<f32>()
            - previous.rows[old..]
                .iter()
                .map(|(_, height)| height)
                .sum::<f32>()
            + self.footer
            - previous.footer
            + self.slack
            - previous.slack
            - f32::from(self.bottom - previous.bottom)
    }
}
impl Follow {
    /// stepFollowSpring: advance over `frames` and return the distance left.
    fn step(
        &mut self,
        mut offset: f32,
        grew: f32,
        mut frames: f32,
        sample_frames: f32,
        max_speed: f32,
    ) -> f32 {
        if grew < -1. {
            self.growth = 0.;
        } else {
            let observed = max_speed.min(grew.max(0.) / sample_frames.max(0.25));
            self.growth += 0.12 * (observed - self.growth);
        }
        let lead = (self.growth * 9.).min(32.);
        let mut velocity = self.velocity;
        while frames > 0. && offset > 0. {
            let h = frames.min(1.);
            frames -= h;
            let diff = (offset - lead).max(0.);
            velocity += h * ((0.7 * velocity + 0.05 * diff) / 1.25 - velocity);
            velocity = velocity.min(max_speed - self.growth);
            offset = (offset - (velocity + self.growth) * h).max(0.);
        }
        self.velocity = velocity;
        offset
    }
    fn add_shift(&mut self, shift: f32, viewport_height: f32, bot: bool) {
        let limit = (viewport_height * 0.75).max(0.);
        let offset = self.offset + shift;
        self.offset = if bot {
            offset.max(-limit)
        } else {
            offset.clamp(-limit, limit)
        };
        self.grown += shift;
    }
    fn reset(&mut self) {
        let measured = self.measured.take();
        let until = self.until;
        *self = Self::default();
        self.measured = measured;
        self.until = until;
    }
    fn settle(&mut self, now: Instant) {
        let (velocity, growth) = (self.velocity, self.growth);
        self.reset();
        self.velocity = velocity;
        self.growth = growth;
        self.last_frame = Some(now);
        self.last_step = Some(now);
        self.settled_at = Some(now);
    }
}

/// botSpawnedSessions: sessions the run at `turn..end` started with
/// `sessions.start`, and those `known` to be launched that it followed up with
/// `sessions.send`.
pub(crate) fn run_launches(
    source: &[Row],
    turn: usize,
    end: usize,
    known: impl Fn(i64) -> bool,
) -> Vec<i64> {
    let mut found = Vec::new();
    let mut at = turn;
    while at < end {
        let next = (at + 1..end).find(|&i| source[i].first).unwrap_or(end);
        if source[at].role == "bot-launch" {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&source[at].text)
                && let Some(id) = value["sessionId"]
                    .as_i64()
                    .or_else(|| native_code_core::bot::work::session_handle(&value["sessionId"]))
                && !found.contains(&id)
            {
                found.push(id);
            }
        } else if source[at].role == "tool" {
            let text: String = source[at..next].iter().map(|r| r.text.as_str()).collect();
            if text.contains("sessions.")
                && let Some(tool) = parse_tool(&text)
            {
                for (action, result) in native_code_core::bot::work::app_session_receipts(&tool) {
                    let id = result["sessionId"]
                        .as_i64()
                        .or_else(|| {
                            native_code_core::bot::work::session_handle(&result["sessionId"])
                        })
                        .or_else(|| native_code_core::bot::work::session_handle(&result["id"]))
                        .or_else(|| {
                            (result["submitted"] == true)
                                .then(|| {
                                    native_code_core::bot::work::session_handle(
                                        &result["sessionId"],
                                    )
                                })
                                .flatten()
                        });
                    if let Some(id) = id
                        && (action == "sessions.start" || known(id))
                        && !found.contains(&id)
                    {
                        found.push(id);
                    }
                }
            }
        }
        at = next;
    }
    found
}

/// Whether the Bot has said something the user can read in `from..to`: the
/// opening sentence of any run there. A message the user sends after it reads
/// as the next line of the chat, not as part of the prompt above.
pub(crate) fn bot_spoke(source: &[Row], from: usize, to: usize) -> bool {
    let mut working = false;
    for (at, row) in source[from.min(to)..to].iter().enumerate() {
        if row.is_prompt() {
            working = false;
        } else if row.first && row.role != "reasoning" && !progress::is_note(row) {
            if !working && row.role == "assistant" {
                // One message spans its first row and the continuations after it.
                let at = from.min(to) + at;
                let text: String = std::iter::once(row)
                    .chain(source[at + 1..to].iter().take_while(|r| !r.first))
                    .map(|r| r.text.as_str())
                    .collect();
                let text = text.trim();
                if !text.is_empty() && !text.starts_with("<reaction>") {
                    return true;
                }
            }
            working = true;
        }
    }
    false
}
/// The first row of the prompt block that opens `turn`.
pub(crate) fn prompt_start(source: &[Row], turn: usize) -> usize {
    let mut at = turn.min(source.len());
    while at > 0 && source[at - 1].is_prompt() {
        at -= 1;
    }
    at
}
/// groupBotChatTurns: the turn a completion run at `turn` continues, if any.
pub(crate) fn bot_continues(source: &[Row], turn: usize) -> Option<usize> {
    let last = turn.checked_sub(1)?;
    if !source.get(last).is_some_and(|r| r.is_prompt()) {
        return None;
    }
    let prompt = prompt_start(source, turn);
    if prompt == 0
        || source[prompt..turn].iter().any(|r| r.role != "bot-system")
        || source[prompt - 1].is_prompt()
        || dates::bot_opens_stretch(source, prompt)
    {
        return None;
    }
    Some(
        source[..prompt]
            .iter()
            .rposition(|r| r.is_prompt())
            .map_or(0, |i| i + 1),
    )
}
/// botWorkStatus: a short status for the turn's latest activity.
pub(crate) fn bot_work_label(source: &[Row], group: usize) -> String {
    bot_work_label_with(source, group, |at| {
        let end = (at + 1..source.len())
            .find(|&i| source[i].first)
            .unwrap_or(source.len());
        let text: String = source[at..end].iter().map(|r| r.text.as_str()).collect();
        ToolFacts::parse(&text).map(Arc::new)
    })
}

fn bot_work_label_with(
    source: &[Row],
    group: usize,
    mut tool_at: impl FnMut(usize) -> Option<Arc<ToolFacts>>,
) -> String {
    let turn = source[group.min(source.len())..]
        .iter()
        .rposition(|r| r.is_prompt())
        .map_or(group, |i| group + i + 1);
    const THINKING: [&str; 4] = [
        "Thinking…",
        "Pondering…",
        "Considering…",
        "Working it through…",
    ];
    let end = (turn..source.len())
        .find(|&i| source[i].is_prompt())
        .unwrap_or(source.len());
    let mut thought = 0usize;
    let mut latest = None;
    let mut reasoning = None;
    for (ix, row) in source[turn..end].iter().enumerate() {
        if !row.first {
            continue;
        }
        match row.role.as_str() {
            "assistant" => {
                thought += 1;
                latest = None;
                reasoning = None;
            }
            "reasoning" => {
                thought += 1;
                latest = None;
                reasoning = Some(turn + ix);
            }
            "tool" => {
                latest = Some(turn + ix);
                reasoning = None;
            }
            _ => {}
        }
    }
    let message = |at: usize| -> String {
        let end = (at + 1..source.len())
            .find(|&i| source[i].first)
            .unwrap_or(source.len());
        source[at..end].iter().map(|r| r.text.as_str()).collect()
    };
    // A reasoning summary's own heading says what it is working on.
    if let Some(heading) = reasoning.and_then(|at| reasoning_heading(&message(at))) {
        return format!("{heading}…");
    }
    let Some(facts) = latest.and_then(&mut tool_at) else {
        return THINKING[thought.saturating_sub(1) % THINKING.len()].into();
    };
    let tool = &facts.call;
    if tool.is_milestone() {
        return if tool.state != ToolState::Running {
            "Thinking…".into()
        } else if tool.is_handoff() {
            format!("{}…", tool.summary().0)
        } else {
            "Compacting context…".into()
        };
    }
    tool_status(tool)
}
/// A reasoning summary's heading, as Codex writes them (`**Finding the repo**`),
/// when it is short enough for a status line.
fn reasoning_heading(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let heading = line
        .strip_prefix("**")
        .and_then(|l| l.strip_suffix("**"))
        .or_else(|| line.strip_prefix('#').map(|l| l.trim_start_matches('#')))?
        .trim()
        .trim_end_matches(['.', ':', '…']);
    let words = heading.split_whitespace().count();
    ((1..=8).contains(&words) && heading.chars().count() <= 60).then(|| heading.to_owned())
}
/// What a running tool is doing, in the user's words where we can tell.
fn tool_status(tool: &ToolCall) -> String {
    let shown = tool.presentation();
    if let Some(connector) = &shown.connector {
        return format!("{} · {}…", connector.app_name, connector.title);
    }
    let app = native_code_core::tool::app_tool(&tool.name)
        || shown
            .command
            .as_deref()
            .and_then(native_code_core::tool::app_cli_action)
            .is_some();
    if app {
        return format!("{} {}…", shown.action, shown.target);
    }
    if let Some(step) = tool.web_step() {
        return match step {
            WebStep::Search => "Searching the web…".into(),
            WebStep::Fetch => "Reading page…".into(),
            WebStep::Docs => "Checking web tools…".into(),
        };
    }
    let (action, _) = tool.summary();
    match action.as_str() {
        "Run" => {
            // The model's own one-line description of the command, when given.
            if let Some(description) = shown
                .description
                .as_deref()
                .map(|d| d.trim().trim_end_matches(['.', '…']))
                .filter(|d| !d.is_empty() && d.chars().count() <= 60)
            {
                return format!("{description}…");
            }
            command_status(shown.command.as_deref().unwrap_or("")).into()
        }
        "Edit" | "Write" => "Editing file…".into(),
        "Read" => "Reading file…".into(),
        "Search" => "Searching the web…".into(),
        "Find" | "List" | "Glob" | "Grep" => "Exploring project…".into(),
        "Agent" | "Task" => "Running agent…".into(),
        _ => mcp_status(&tool.name).unwrap_or_else(|| "Using tool…".into()),
    }
}
/// A status for a shell command the model did not describe.
fn command_status(command: &str) -> &'static str {
    let mut words = command.split_whitespace();
    match (words.next().unwrap_or(""), words.next().unwrap_or("")) {
        ("gh", "pr") => "Looking at pull requests…",
        ("gh", "issue") => "Looking at issues…",
        ("gh", "run" | "workflow") => "Checking CI…",
        ("gh", "search" | "repo") => "Searching GitHub…",
        ("gh", _) => "Checking GitHub…",
        ("git", _) => "Checking git…",
        ("curl" | "wget", _) => "Fetching from the web…",
        ("npm" | "bun" | "pnpm" | "yarn" | "cargo" | "make", _) => "Running a build…",
        _ => "Running command…",
    }
}
/// `mcp__github__search_repositories` → "Search repositories…".
fn mcp_status(name: &str) -> Option<String> {
    let tool = name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .map(|(_, tool)| tool)?;
    let words = tool.replace(['_', '-'], " ");
    let mut chars = words.trim().chars();
    let first = chars.next()?;
    Some(format!("{}{}…", first.to_uppercase(), chars.as_str()))
}
/// isEmojiOnlyMessage: up to three emoji, which read as a reaction.
pub(crate) fn is_emoji_only(text: &str) -> bool {
    use unicode_segmentation::UnicodeSegmentation;
    let mut count = 0;
    for grapheme in text.trim().graphemes(true) {
        if grapheme.trim().is_empty() {
            continue;
        }
        let first = grapheme.chars().next().unwrap_or_default() as u32;
        let picture = matches!(first, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2300..=0x23FF | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x00A9 | 0x00AE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21AA)
            || grapheme.contains('\u{20E3}');
        count += 1;
        if !picture || count > 3 {
            return false;
        }
    }
    count > 0
}

/// A single clipping boundary across virtualized siblings, matching React's
/// grid body. Fully revealed steps keep their height; only the boundary row clips.
struct PhaseLayout {
    width: Pixels,
    height: f32,
    rows: HashMap<(usize, usize), (f32, f32)>,
}
impl PhaseLayout {
    fn row_progress(&self, key: (usize, usize), progress: f32) -> f32 {
        let (top, height) = self.rows[&key];
        if height <= 0. {
            return 0.;
        }
        ((self.height * progress - top) / height).clamp(0., 1.)
    }
}

/// Per-turn aggregates derived from source rows and cached tool facts. Tail
/// patches update them incrementally so streaming does not rescan the turn.
#[derive(Default)]
struct TurnCache {
    end: usize,
    assistant_rows: Vec<usize>,
    /// Tool and background-job rows, in source order.
    work_rows: Vec<usize>,
    failed_plain_rows: Vec<usize>,
    connector_rows: Vec<usize>,
    /// `(row, kind, id)`: kind 0 = bot-launch row, 1 = started, 2 = handle to look up.
    launch_candidates: Vec<(usize, u8, i64)>,
    version: u64,
    runs_version: u64,
    runs: Option<Arc<phases::ShownRuns>>,
    git_key: Option<(u64, bool, Option<usize>)>,
    git_card: Option<Arc<git_turns::GitCard>>,
}

struct TurnSnapshot {
    end: usize,
    awaiting_answer: Option<usize>,
    final_answer: Option<usize>,
    has_work: bool,
    ready: bool,
    git_card: Option<Arc<git_turns::GitCard>>,
    turn_runs_apply: bool,
    runs: Arc<phases::ShownRuns>,
    failed_work: usize,
    launches: Vec<i64>,
}

pub(crate) struct TranscriptView {
    selection: selection::Selection,
    selection_focus: Option<gpui::FocusHandle>,
    links: links::State,
    work_item_cards: user_links::Cards,
    source: Vec<Row>,
    /// Parsed tool-call facts aligned with `source`, kept in sync by
    /// `patch_view`, history loads and `stop_streaming`.
    facts: Vec<Option<Arc<ToolFacts>>>,
    /// Phase scan over the whole source, extended incrementally on tail patches.
    activity: Option<Arc<phases::Activity>>,
    /// Per-turn derived aggregates keyed by turn start row.
    turn_cache: HashMap<usize, TurnCache>,
    source_bytes: usize,
    attachment_images: HashMap<String, gpui::Entity<attachments::Photo>>,
    visuals: HashMap<usize, visuals::CachedVisual>,
    /// Effective publication row of each visual id, kept in sync with
    /// `source` so streaming deltas do not re-scan the whole transcript.
    latest_visuals: HashMap<String, usize>,
    /// Control-event logs of this conversation's visuals by visual id: a view
    /// recreated on reload replays them so the user's choices survive.
    visual_state: HashMap<String, Vec<(String, serde_json::Value)>>,
    store: Option<crate::runtime::Database>,
    artifact_cards: HashMap<usize, artifact_rows::CachedArtifact>,
    image_cards: HashMap<usize, Entity<tools::image::GeneratedImageCard>>,
    web_cards: HashMap<usize, Entity<tools::web::WebCard>>,
    /// Visual ids the answers place in their prose.
    placed: HashSet<String>,
    /// Placed visuals by id: their message's start and document.
    published: HashMap<String, (usize, Arc<native_code_core::visual::VisualDocument>)>,
    history_position: Option<history::HistoryPosition>,
    history_start: usize,
    history_loading: bool,
    history_requested: bool,
    /// Rows of older pages above the store's window. Store row `i` is `base + i`.
    base: usize,
    /// The store cursor for the turns above the loaded rows, if any.
    history_before: Option<i64>,
    /// The store cursor for the turns just above the window, which older
    /// pages loaded here don't move: a paired phone pages from the window.
    window_before: Option<i64>,
    history_pager: Option<history::HistoryPager>,
    /// The last page read failed; only a scroll retries it.
    history_failed: bool,
    history_search: Option<(usize, String)>,
    prepared_parsers: HashMap<usize, MarkdownParser>,
    bot: bool,
    bot_groups: std::cell::RefCell<HashMap<usize, usize>>,
    /// The Bot's mascot, colour and name, which sign its turns.
    bot_look: Option<(String, u32, SharedString)>,
    /// Absolute source index of the first row the reader has not seen yet;
    /// the first assistant reply at or after it gets the "NEW" divider.
    unread_from: Option<usize>,
    /// The turn whose actions show, and since when, as `.turn-actions-hover`.
    hovered_turn: Option<(usize, Instant)>,
    /// The prompt message whose copy action shows.
    hovered_prompt: Option<usize>,
    /// The prompt whose action strip the pointer is on. The strip hangs
    /// below the row's hitbox, so leaving the row must not hide it.
    hovered_prompt_actions: Option<usize>,
    /// Message whose hover-only decoration overlay keeps its controls mounted
    /// while the pointer sits on them, outside the row's own hitbox.
    hovered_decorations: Option<usize>,
    /// Every hovered row, by key. Entering the next row can arrive before
    /// leaving the last, so the turn or message is hovered while any row is.
    hover_rows: HashMap<(usize, usize), HoveredRow>,
    /// Messages entering the chat, by source start, as useBottomChatMotion.
    entrances: HashMap<usize, Instant>,
    /// The emoji a Bot answered a prompt with, by the prompt's start.
    reactions: HashMap<usize, (String, Option<Instant>)>,
    /// Persisted reactions and pins for this conversation.
    chat_meta: native_code_core::transcript::ChatMeta,
    /// Open message context menu, if any.
    message_menu: Option<chat_actions::MessageMenu>,
    /// Open reaction palette, if any.
    reaction_palette: Option<chat_actions::ReactionPalette>,
    /// Stable anchors for each message's reaction trigger.
    reaction_anchors: HashMap<usize, crate::popover::AnchorSlot>,
    /// Message briefly highlighted after jumping from the pinned bar.
    highlighted_message: Option<(usize, Instant)>,
    /// Pinned message waiting for its historical page to load.
    pending_jump: Option<usize>,
    follow: Follow,
    /// botPendingTranscriptBlocks: queued messages, after the transcript.
    pending: Vec<PendingMessage>,
    /// The outbox keeps this message until storage accepts it, but its prompt
    /// and Thinking header are already painted in the source transcript.
    submitted_bot_message: Option<String>,
    saved_draft: Option<native_code_core::follow_up::Message>,
    /// Pending messages just taken, including any entrance still in flight.
    taken: Vec<TakenMessage>,
    pending_entrances: HashMap<String, Instant>,
    /// Delegation cards that were expanded past their four-line quote limit.
    expanded_delegations: HashSet<String>,
    /// Entrance and status-transition clocks for delegation cards, by card id.
    delegation_motions: HashMap<String, DelegationCardState>,
    /// Entrance and status-transition clocks for launched-thread cards.
    launch_motions: HashMap<i64, DelegationCardState>,
    /// The same for the job results that arrive while the reader watches.
    job_motions: HashMap<usize, DelegationCardState>,
    launches: HashMap<i64, LaunchView>,
    /// Background tasks the current turn still waits on, streaming cards at
    /// the tail until their result arrives.
    running_jobs: Vec<native_code_core::provider::BackgroundTask>,
    /// Whether a one-second timer is keeping live launch elapsed labels fresh.
    launch_ticker: bool,
    /// A clock for the tool and task shimmers.
    started_at: Instant,
    /// One clock per frame for row motion. The list measures rows and the
    /// footer re-measures them; mixed times leave the spacer a few pixels
    /// short of a fast disclosure, so an anchored prompt bounces.
    frame_now: Instant,
    measurements: measurements::Measurements,
    markdown_cache: markdown::RenderCache,
    messages: Vec<Message>,
    rows: Vec<UiRow>,
    streaming: bool,
    perf_scroll: perf_scroll::PerfScroll,
    chat_layout: bool,
    anchor_prompts: bool,
    smooth_reveal: bool,
    /// Show a running phase's steps as they happen instead of its summary.
    live_steps: bool,
    /// Finished replies fold their work under "worked for".
    fold_work: bool,
    /// Timing of each live tool call, keyed by the call's own id.
    tool_timings: HashMap<String, (Instant, Option<std::time::Duration>)>,
    /// The chat text scale as a multiplier (1.0 at 100%): transcript content
    /// only, never the chrome. Set through [`Self::apply_preferences`].
    pub(crate) text_scale: f32,
    search_match: Option<(usize, String)>,
    highlights: HashMap<u64, Option<Arc<HighlightedDocument>>>,
    highlighting: HashSet<u64>,
    highlight_queue: VecDeque<Arc<Fence>>,
    highlight_active: bool,
    highlight_epoch: u64,
    highlight_order: VecDeque<(u64, usize)>,
    highlight_bytes: usize,
    copied: Option<u64>,
    copied_detail: Option<usize>,
    copied_response: Option<(usize, Instant)>,
    todo_pending: HashSet<usize>,
    todo_feedback: HashMap<usize, Result<(), String>>,
    action_anchors: HashMap<(usize, &'static str), AnchorSlot>,
    hovered_action: Option<(usize, &'static str)>,
    /// Each work phase's tile, its own view so a hover redraws only it.
    phase_tiles: HashMap<usize, Entity<crate::phase_tile::PhaseTile>>,
    /// Each reply's "worked for" tile, keyed by turn.
    work_tiles: HashMap<usize, Entity<crate::phase_tile::PhaseTile>>,
    pub(crate) target_action: Option<(usize, native_code_core::response::TransferKind)>,
    document: bool,
    /// A read-only document embedded in a card or viewer: no jump-to-tail pill.
    embedded: bool,
    /// A read-only inline activity surface: no transcript insets or footer.
    inline_activity: bool,
    /// Setting: show the Bot's activity button and inline panel.
    show_activity: bool,
    /// Bot turns whose inline activity panel is expanded.
    activity_open: HashSet<usize>,
    /// Settled turn groups whose progress notes are unfolded.
    progress_open: HashSet<usize>,
    /// The turn group showing a live step card instead of the header ticker.
    live_card: Option<usize>,
    /// Each open panel's child transcript, keyed by the turn row index.
    activity_panels: HashMap<usize, Entity<TranscriptView>>,
    side_question: bool,
    pub(crate) file_link_base: Option<String>,
    expanded: HashSet<usize>,
    agent_panels: tasks::AgentPanels,
    /// User messages opened past their four-line clamp, by start.
    expanded_prompts: HashSet<usize>,
    /// Collapsed user messages whose later chunks are hidden, by start.
    clamped_prompts: HashSet<usize>,
    phases: HashMap<usize, bool>,
    phase_toggle: Option<usize>,
    phase_layouts: HashMap<usize, PhaseLayout>,
    phase_scrolls: HashMap<usize, live_phase::LiveScroll>,
    windowed_phases: HashSet<usize>,
    phase_max_height: Pixels,
    work_folds: HashMap<usize, bool>,
    reveals: HashMap<usize, PacedText>,
    live_start: usize,
    motions: HashMap<(usize, usize), Motion>,
    reflow: crate::reflow_motion::ReflowMotion,
    frame_scheduled: bool,
    last_motion_frame: Option<Instant>,
    visible: bool,
    viewport: Bounds<Pixels>,
    anchor_turn: Option<usize>,
    prompt_rise: Option<(usize, Instant)>,
    /// The mode or /visualize burst inside a just-sent prompt.
    burst: Option<burst::Burst>,
    prompt_rise_pending: bool,
    introduced_prompt: Option<usize>,
    show_jump: bool,
    commit_files: git_turns::CommitFiles,
    copied_commit: Option<(String, Instant)>,
    /// The conversation's git action pill holds the column's left end, so the
    /// jump button moves from the center to the right end.
    jump_beside_pill: bool,
    jump_anchor: crate::popover::AnchorSlot,
    scroll_bound: bool,
    fold_targets: HashMap<usize, Option<usize>>,
    step_queue: HashMap<usize, Instant>,
    seen_steps: HashSet<usize>,
    pub(crate) turns: HashMap<usize, native_code_core::agent::TurnInfo>,
    provider: String,
    model: String,
    active_provider_turn_id: Option<String>,
    started: Option<std::time::Instant>,
    elapsed: HashMap<usize, std::time::Duration>,
    outline: outline::Outline,
    pub(crate) list: ListState,
    pub(crate) rendered: usize,
    pub(crate) render_passes: usize,
    #[cfg(test)]
    rebuild_passes: usize,
    #[cfg(test)]
    tail_rebuilds: usize,
}
impl TranscriptView {
    pub(crate) fn side_question(&mut self) {
        self.side_question = true;
    }
    pub(crate) fn activity(rows: Vec<Row>, cx: &mut Context<Self>) -> Self {
        let mut view = Self::new();
        view.document = true;
        view.embedded = true;
        view.inline_activity = true;
        view.list.set_follow_mode(FollowMode::Normal);
        view.patch(0, rows, cx);
        view.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        view
    }
    /// A user bubble's fill: a Bot signs its user turns with the Bot's
    /// identity colour (AA-darkened for white ink); other threads keep the
    /// theme accent.
    fn bubble_fill(&self) -> gpui::Hsla {
        if self.bot
            && let Some((_, color, _)) = &self.bot_look
        {
            identity_bubble_fill(*color)
        } else {
            user_bubble_fill()
        }
    }
    fn bubble_ink(&self) -> gpui::Hsla {
        if self.bot && self.bot_look.is_some() {
            identity_bubble_ink()
        } else {
            user_bubble_ink()
        }
    }
    /// Marks the first unseen source row (`rows` is counted in the Bot's
    /// displayed rows, like `Bot.seen_rows`). `None` clears the divider.
    pub(crate) fn set_unread_from(&mut self, rows: Option<usize>, cx: &mut Context<Self>) {
        let absolute = rows.map(|rows| self.base + rows);
        if self.unread_from == absolute {
            return;
        }
        self.unread_from = absolute;
        if !self.rows.is_empty() {
            self.list.remeasure_items(0..self.rows.len());
        }
        cx.notify();
    }
    /// The thin accent rule between read and unseen replies, labelled NEW.
    fn unread_separator(&self, start: usize) -> Option<gpui::AnyElement> {
        if !self.bot || self.document {
            return None;
        }
        let from = self.unread_from?;
        if from == 0 || start < from {
            return None;
        }
        let message = self.messages.iter().find(|m| m.start == start)?;
        if message.role != "assistant" {
            return None;
        }
        // Only the first unseen assistant reply carries the divider.
        if self
            .messages
            .iter()
            .any(|m| m.role == "assistant" && m.start >= from && m.start < start)
        {
            return None;
        }
        let accent: gpui::Hsla = self
            .bot_look
            .as_ref()
            .map(|(_, color, _)| rgb(*color).into())
            .unwrap_or_else(accent_color);
        Some(
            div()
                .id("bot-unread-separator")
                .debug_selector(|| "bot-unread-separator".into())
                .aria_label("New messages")
                .w_full()
                .flex()
                .items_center()
                .gap(px(10.))
                .pt(px(6.))
                .pb(px(10.))
                .child(div().flex_1().h(px(1.)).bg(accent.opacity(0.55)))
                .child(
                    div()
                        .text_size(px(10.))
                        .line_height(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(accent)
                        .child("NEW"),
                )
                .child(div().flex_1().h(px(1.)).bg(accent.opacity(0.55)))
                .into_any_element(),
        )
    }
    /// AgentTranscript with `agentMascot`, `bottomAligned` and `inlineWork`.
    pub(crate) fn bot_mode(&mut self, mascot: &str, color: u32, name: &str) {
        self.bot_look = Some((mascot.into(), color, name.to_owned().into()));
        if self.bot {
            return;
        }
        self.bot = true;
        self.anchor_prompts = false;
        self.chat_layout = true;
        // A short chat rests on the composer, like `justify-end`.
        self.list = ListState::new(self.rows.len() + 1, ListAlignment::Bottom, px(320.));
        self.list.set_follow_mode(FollowMode::Tail);
        self.scroll_bound = false;
    }
    pub(crate) fn reveal_search(&mut self, row: usize, query: &str, cx: &mut Context<Self>) {
        if row < self.history_start {
            self.history_search = Some((row, query.into()));
            self.list.pause_following_tail();
            self.load_older_history(cx);
            return;
        }
        let start = self
            .messages
            .iter()
            .rev()
            .find(|m| m.start <= row)
            .map(|m| m.start)
            .unwrap_or(row);
        let turn = self
            .messages
            .iter()
            .rev()
            .find(|m| m.start <= row)
            .map(|m| m.turn)
            .unwrap_or(0);
        self.search_match = Some((start, query.to_owned()));
        self.expanded.insert(start);
        self.expanded_prompts.insert(start);
        self.work_folds.insert(turn, true);
        for message in &self.messages {
            if message.turn == turn {
                self.phases.insert(message.start, true);
            }
        }
        self.list.pause_following_tail();
        self.rebuild(0, cx);
        let candidates = || {
            self.rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.key.0 == start && !matches!(r.body, Body::WorkLine { .. }))
        };
        let matching = candidates()
            .find(|(_, r)| {
                let text = match &r.body {
                    Body::Markdown(md) => markdown::row_text(md),
                    Body::Plain(text) => text.to_string(),
                    Body::Interjection(note) => note.text.clone(),
                    Body::Tool { .. } => query.to_owned(),
                    _ => String::new(),
                };
                !native_code_core::search::literal_ranges(&text, query).is_empty()
            })
            .map(|(ix, _)| ix);
        if let Some(item_ix) = matching.or_else(|| candidates().next().map(|(ix, _)| ix)) {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: px(0.),
            });
        }
        cx.notify();
    }
    /// The rows of the store's window, numbered as the store numbers them.
    /// Older pages above it are read-only and never part of a save.
    pub(crate) fn source_rows(&self) -> &[Row] {
        &self.source[self.base..]
    }
    /// Every loaded row, older pages included, numbered as this view's turns
    /// and response actions are.
    pub(crate) fn history_rows(&self) -> &[Row] {
        &self.source
    }
    /// Whether `history_rows` holds every turn, not only the newest pages.
    pub(crate) fn history_complete(&self) -> bool {
        self.history_before.is_none()
    }
    /// Local artifact store used by artifact cards.
    pub(crate) fn set_store(&mut self, store: crate::runtime::Database) {
        self.store = Some(store);
    }
    pub(crate) fn document(text: String, cx: &mut Context<Self>) -> Self {
        Self::document_with(text, false, cx)
    }

    /// A document rendered inside an artifact card or viewer. It never shows
    /// the transcript's jump-to-tail pill over its preview.
    pub(crate) fn document_embedded(text: String, cx: &mut Context<Self>) -> Self {
        Self::document_with(text, true, cx)
    }

    fn document_with(text: String, embedded: bool, cx: &mut Context<Self>) -> Self {
        let mut view = Self::new();
        view.document = true;
        view.embedded = embedded;
        // A document reads from its top. Chat's tail-follow would open it
        // scrolled to the end and keep it pinned there on every rebuild.
        view.list.set_follow_mode(FollowMode::Normal);
        view.patch(
            0,
            vec![Row {
                role: "assistant".into(),
                text,
                first: true,
                sent_at: None,
            }],
            cx,
        );
        view.list.scroll_to(ListOffset {
            item_ix: 0,
            offset_in_item: px(0.),
        });
        view
    }
    /// liveAgents.ts's toLiveAgent: the last turn's latest tool, as "Read
    /// src/app.rs", when that turn was sent, and how long it ran once done.
    pub(crate) fn live_turn(&self, cwd: &str) -> (Option<String>, Option<u64>, Option<u64>) {
        let Some(prompt) = self.source.iter().rposition(|r| r.first && r.is_prompt()) else {
            return (None, None, None);
        };
        let turn = (prompt + 1..self.source.len())
            .find(|&at| self.source[at].first)
            .unwrap_or(self.source.len());
        let tool = (turn..self.source.len())
            .rev()
            .find(|&at| self.source[at].first && self.source[at].role == "tool")
            .and_then(|at| self.facts.get(at).and_then(|facts| facts.as_deref()))
            .map(|facts| {
                let shown = facts.call.presentation_in(Some(cwd));
                [shown.action, shown.target]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|label| !label.is_empty());
        let duration = self
            .turns
            .get(&turn)
            .filter(|info| info.has_duration())
            .map(|info| info.duration_ms);
        (tool, self.source[prompt].sent_at, duration)
    }
    /// Follow-ups delivered during a provider run share its original receipt.
    pub(crate) fn active_turn(&self) -> Option<usize> {
        let start = self.live_start.min(self.source.len());
        let prompt = self.source[start..]
            .iter()
            .position(|row| row.first && row.is_prompt())?
            + start;
        Some(
            (prompt + 1..self.source.len())
                .find(|&at| self.source[at].first)
                .unwrap_or(self.source.len()),
        )
    }
    pub(crate) fn metrics(&mut self, metrics: native_code_core::agent::TurnMetrics) {
        let Some(turn) = self.active_turn() else {
            return;
        };
        self.turns.entry(turn).or_default().metrics = Some(metrics);
    }
    pub(crate) fn record_provider_turn(&mut self, id: String) {
        self.active_provider_turn_id = Some(id.clone());
        let Some(turn) = self.active_turn() else {
            return;
        };
        self.turns.entry(turn).or_default().provider_turn_id = Some(id);
    }
    /// Source rows of the turn that starts at or before `turn`, and its end.
    fn response_range(&self, turn: usize) -> std::ops::Range<usize> {
        let end = (turn..self.source.len())
            .find(|&i| {
                self.source[i].is_prompt() && !(self.bot && self.bot_next_run_continues(turn, i))
            })
            .unwrap_or(self.source.len());
        let mut start = self.source[..turn.min(self.source.len())]
            .iter()
            .rposition(|r| r.is_prompt())
            .unwrap_or(turn);
        while start > 0 && !self.source[start].first {
            start -= 1;
        }
        start..end
    }
    pub(crate) fn response_rows(&self, turn: usize) -> (Vec<Row>, Vec<Row>) {
        let range = self.response_range(turn);
        (
            self.source[range.clone()].to_vec(),
            self.source[..range.end].to_vec(),
        )
    }
    /// The turn's response prose without cloning its rows. Actions rows render
    /// and measure on every scroll frame, so copying the whole transcript here
    /// made a long thread quadratic.
    fn response_prose(&self, turn: usize) -> String {
        let range = self.response_range(turn);
        native_code_core::response::prose(&self.source[range])
    }
    pub(crate) fn todo_result(
        &mut self,
        turn: usize,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.todo_pending.remove(&turn);
        let success = result.is_ok();
        self.todo_feedback.insert(turn, result);
        if success && self.selection_turn() == Some(turn) {
            self.selection.clear();
        }
        cx.notify();
        if success {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.todo_feedback.remove(&turn);
                    cx.notify();
                });
            })
            .detach();
        }
    }
    /// TurnDuration with `revealOnHover`: copy, save as to-do and activity in
    /// the turn's fixed gap, then its time, shown while the turn is hovered.
    fn bot_actions(
        &mut self,
        turn: usize,
        message_start: usize,
        output: String,
        before_user: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let copied = self.copied_response.is_some_and(|(id, _)| id == turn);
        let saved = self.todo_feedback.get(&turn).is_some_and(|r| r.is_ok());
        let pending = self.todo_pending.contains(&turn);
        // Reaction and pin controls ride this same strip. Mounting them here
        // instead of floating them below the message keeps every hover
        // control on one baseline and clear of the copy/save/quote icons.
        let keep_open = self.controls_keep_open(message_start);
        let show_controls = self.message_hovered(message_start) || keep_open;
        let opacity = match self.hovered_turn {
            Some((hovered, since)) if hovered == turn => {
                (since.elapsed().as_secs_f32() / HOVER_FADE).min(1.)
            }
            _ if copied || pending || keep_open => 1.,
            _ => 0.,
        };
        let completed_at = self
            .turns
            .iter()
            .filter(|(run, _)| self.bot_group_start(**run) == turn)
            .max_by_key(|(run, _)| *run)
            .and_then(|(_, info)| info.completed_at);
        let dot = || {
            div()
                .size(px(3.))
                .flex_shrink_0()
                .rounded_full()
                .bg(content(0.25))
        };
        let mut actions = div().flex().flex_shrink_0().items_center().gap_1();
        // The controls mount into a slot that is always reserved, so hovering
        // (or leaving) the message never shifts the action icons under the
        // pointer.
        let controls = show_controls.then(|| self.decoration_controls(message_start, cx));
        actions = actions.child(
            div()
                .w(px(52.))
                .flex()
                .items_center()
                .when_some(controls, |d, controls| d.child(controls)),
        );
        if output.is_empty() {
            actions = actions.child(icon("check", 14.).text_color(content(0.4)));
        } else {
            let text = output.clone();
            let quote = output.clone();
            actions = actions
                .child(
                    response_actions::button(
                        turn,
                        "bot-copy-response",
                        if copied { "Copied" } else { "Copy response" },
                        if copied { "check" } else { "response-copy" },
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        let born = Instant::now();
                        this.copied_response = Some((turn, born));
                        cx.notify();
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_secs(2))
                                .await;
                            let _ = this.update(cx, |this, cx| {
                                if this.copied_response == Some((turn, born)) {
                                    this.copied_response = None;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    })),
                )
                .child(
                    response_actions::button(
                        turn,
                        "bot-note-response",
                        if saved {
                            "Saved to To-dos"
                        } else if pending {
                            "Saving to-do…"
                        } else {
                            "Save as to-do"
                        },
                        if saved { "check" } else { "response-note" },
                        false,
                    )
                    .when(pending, |d| d.opacity(0.4))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.todo_pending.insert(turn) {
                            this.todo_feedback.remove(&turn);
                            cx.emit(ResponseRequest::SaveTodo {
                                turn,
                                text: output.clone(),
                                selection: false,
                            });
                            cx.notify();
                        }
                    })),
                )
                .child(
                    response_actions::button(
                        turn,
                        "bot-quote-response",
                        "Quote response",
                        "comment-add",
                        false,
                    )
                    .on_click(cx.listener(move |_, _, window, cx| {
                        cx.emit(BotResponseAction::Quote {
                            text: quote.clone(),
                            window: window.window_handle(),
                        })
                    })),
                );
        }
        if self.activity_enabled() {
            let open = self.activity_open.contains(&turn);
            actions = actions.child(
                response_actions::button(
                    turn,
                    "bot-response-activity",
                    if open {
                        "Hide activity"
                    } else {
                        "Show activity"
                    },
                    "list-bullet",
                    open,
                )
                .aria_expanded(open)
                .debug_selector(move || format!("bot-response-activity-{turn}"))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_activity(turn, cx))),
            );
        }
        div()
            .id(("bot-turn-actions", turn))
            .relative()
            .top(px(-4.))
            .h(px(24.))
            .mb(px(if before_user { 0. } else { 4. }))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .overflow_hidden()
            .text_size(px(14.))
            .text_color(content(0.4))
            .opacity(opacity)
            .child(actions)
            .when_some(completed_at, |d, time| {
                d.child(dot()).child(
                    div()
                        .flex_shrink_0()
                        .text_color(content(0.35))
                        .child(native_code_core::response::local_clock(time)),
                )
            })
            .into_any_element()
    }
    /// The Bot signs its turn with its mascot and name, beside a live ticker.
    fn bot_turn_header(&self, turn: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        // Completion runs share the original turn's header.
        let label = self
            .bot_activity()
            .filter(|(group, _)| *group == turn)
            .map(|(_, label)| label);
        self.bot_header(turn, label, cx)
    }
    /// The visible Bot group the live run is working in. A steer that joined
    /// the provider run before the Bot spoke shares the original group; one
    /// sent after the Bot spoke opens its own group in the chat.
    fn bot_live_group(&self) -> Option<usize> {
        if !self.bot {
            return None;
        }
        // History stays settled until the prompt of the live run arrives at or
        // after `live_start`; a launch or notification gap has no live group.
        let start = self.live_start.min(self.source.len());
        let prompt = start + self.source[start..].iter().rposition(Row::is_prompt)?;
        Some(self.bot_group_start(prompt + 1))
    }
    /// The end of a Bot group's rows. A steer that joined the group before
    /// the Bot spoke lives inside it, so its prompt must not cut the group's
    /// steps off.
    fn bot_group_end(&self, turn: usize) -> usize {
        let group = self.bot_group_start(turn);
        let mut at = turn;
        while at < self.source.len() {
            let prompt = (at..self.source.len())
                .find(|&i| self.source[i].is_prompt())
                .unwrap_or(self.source.len());
            if prompt >= self.source.len() {
                return self.source.len();
            }
            let next = (prompt..self.source.len())
                .find(|&i| !self.source[i].is_prompt())
                .unwrap_or(self.source.len());
            if next >= self.source.len() || self.bot_group_start(next) != group {
                return prompt;
            }
            at = next;
        }
        self.source.len()
    }
    /// The latest live activity, without relabeling a completed turn before
    /// the next prompt arrives.
    fn bot_work_label_cached(&self, group: usize) -> String {
        bot_work_label_with(&self.source, group, |at| {
            self.facts.get(at).and_then(Clone::clone)
        })
    }
    fn bot_activity(&self) -> Option<(usize, String)> {
        if !self.bot || !self.streaming || self.source.len() <= self.live_start {
            return None;
        }
        let latest = self
            .source
            .iter()
            .rposition(|r| r.is_prompt())
            .map_or(0, |ix| ix + 1);
        if latest < self.live_start && self.source[..latest].iter().any(Row::is_prompt) {
            return None;
        }
        let typing = (latest..self.source.len())
            .rev()
            .find(|&at| self.source[at].first && !progress::is_note(&self.source[at]))
            .is_some_and(|message| {
                self.source[message].role == "assistant"
                    && self.source[message..]
                        .iter()
                        .any(|row| !row.text.trim().is_empty())
                    && self.bot_prose_hidden(message)
            });
        let group = self.bot_live_group()?;
        Some((
            group,
            if typing {
                "Typing…".into()
            } else {
                self.bot_work_label_cached(group)
            },
        ))
    }
    fn bot_header(
        &self,
        turn: usize,
        label: Option<String>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let Some((mascot, color, name)) = self.bot_look.clone() else {
            return div().into_any_element();
        };
        let live = label.is_some();
        let meta = self.bot_turn_meta(turn, live);
        let activity_open = self.activity_open.contains(&turn);
        let activity_enabled = self.activity_enabled() && turn < self.source.len();
        let steps = if meta.steps == 1 {
            "1 step".to_owned()
        } else {
            format!("{} steps", meta.steps)
        };
        let mut memory_parts = Vec::new();
        if meta.memory_saved > 0 {
            memory_parts.push(format!("{} saved", meta.memory_saved));
        }
        if meta.memory_forgotten > 0 {
            memory_parts.push(format!("{} forgotten", meta.memory_forgotten));
        }
        let memory =
            (!memory_parts.is_empty()).then(|| format!("Memory: {}", memory_parts.join(", ")));
        let duration = meta
            .duration
            .filter(|duration| !live || duration.as_millis() > 0)
            .map(activity_panel::format_duration);
        let mut aria = steps.clone();
        if let Some(memory) = &memory {
            aria.push_str(&format!(" · {memory}"));
        }
        if let Some(duration) = &duration
            && !live
        {
            aria.push_str(&format!(" · {duration}"));
        }
        if activity_enabled {
            aria.push_str(if activity_open {
                ". Hide activity"
            } else {
                ". Show activity"
            });
        }
        // The Bot's meta line: mascot and name, the turn's steps, memory
        // events and total duration, with the live ticker while it works.
        // Clicking anywhere on the line expands the inline activity panel.
        let pill = div()
            .debug_selector(|| "bot-signature-pill".into())
            .flex()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(px(5.))
            .child(
                crate::tab_tile::mark_tile(
                    &crate::tab_tile::ACTIVITY_TILE,
                    crate::tab_tile::Face::Neutral,
                    crate::bots::avatar::avatar(&mascot, color, "idle", 14., false),
                )
                .flex_shrink_0(),
            )
            .child(
                div()
                    .max_w(px(120.))
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(content(0.62))
                    .child(name),
            );
        let dot = || div().flex_shrink_0().text_color(content(0.25)).child("·");
        let mut row = div()
            .id(("bot-turn-header", turn))
            .debug_selector(move || format!("bot-turn-meta-{turn}"))
            .role(if activity_enabled {
                Role::Button
            } else {
                Role::Label
            })
            .aria_label(aria)
            .aria_expanded(activity_open)
            .flex()
            .min_w(px(0.))
            .items_center()
            .gap(px(6.))
            .py_1()
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(content(0.42))
            .child(pill)
            .child(dot())
            .child(
                div()
                    .debug_selector({
                        let selector = format!("bot-turn-steps-{turn}");
                        move || selector.clone()
                    })
                    .flex_shrink_0()
                    .child(steps),
            )
            .when_some(memory, |d, memory| {
                d.child(dot()).child(
                    div()
                        .debug_selector({
                            let selector = format!("bot-turn-memory-{turn}");
                            move || selector.clone()
                        })
                        .flex_shrink_0()
                        .child(memory),
                )
            });
        if let Some(label) = label {
            row = row.when(self.live_card != Some(turn), |row| {
                row.child(dot()).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .min_w_0()
                        .flex_1()
                        .child(crate::primitives::working_dots(
                            ("bot-working-dots", turn),
                            rgb(color).into(),
                            4.,
                            2.5,
                        ))
                        .child(
                            div()
                                .id(("bot-turn-ticker", turn))
                                .debug_selector(|| "bot-turn-ticker".into())
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(content(0.52))
                                .child(if cx.reduce_motion() {
                                    div().child(label).into_any_element()
                                } else {
                                    crate::activity::shimmer(
                                        label,
                                        self.started.map_or(0., |s| s.elapsed().as_secs_f32()),
                                    )
                                }),
                        ),
                )
            });
        } else if let Some(duration) = duration {
            row = row.child(dot()).child(
                div()
                    .debug_selector({
                        let selector = format!("bot-turn-duration-{turn}");
                        move || selector.clone()
                    })
                    .flex_shrink_0()
                    .font_features(crate::right_panel::tabular())
                    .child(duration),
            );
        }
        if activity_enabled {
            row = row
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .hover(|s| s.text_color(content(0.75)))
                .child(
                    icon(
                        if activity_open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                    )
                    .text_color(content(0.35))
                    .flex_shrink_0(),
                )
                .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                    let key = event.keystroke.key.to_ascii_lowercase();
                    if key == "enter" || key == "space" {
                        this.toggle_activity(turn, cx);
                        cx.stop_propagation();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_activity(turn, cx)));
        }
        row.into_any_element()
    }
    /// BotReactionBadge, on the top left corner of the message it answers.
    fn reaction_badge(&self, prompt: usize) -> Option<gpui::AnyElement> {
        let (emoji, born) = self.reactions.get(&prompt)?;
        // agent-chat-bubble-in: it lands with a small bounce.
        let (scale, opacity) = born.map_or((1., 1.), |born| {
            let t = (born.elapsed().as_secs_f32() / 0.32).min(1.);
            (
                0.9 + 0.1 * crate::reveal::bezier(t, 0.2, 1.4, 0.4, 1.),
                (t / 0.4).min(1.),
            )
        });
        let height = 22. * scale;
        Some(
            div()
                .id(("bot-reaction", prompt))
                .role(Role::Image)
                .absolute()
                .top(px(-10. - (height - 22.) / 2.))
                .left(px(-10.))
                .h(px(height))
                .px(px(7. * scale))
                .flex()
                .items_center()
                .rounded(px(8. * scale))
                .bg(content(0.17))
                .border_1()
                .border_color(content(0.1))
                .text_size(px(11. * scale))
                .line_height(px(11. * scale))
                .opacity(opacity)
                .aria_label(format!("Reacted {emoji}"))
                .child(emoji.clone())
                .into_any_element(),
        )
    }
    /// The sent message's actions, under its bubble while it is hovered.
    fn prompt_actions(&mut self, start: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let end = (start + 1..self.source.len())
            .find(|&i| self.source[i].first)
            .unwrap_or(self.source.len());
        let text: String = self.source[start..end]
            .iter()
            .map(|r| r.text.as_str())
            .collect();
        let copied = self.copied.is_some_and(|id| id == start as u64);
        let sent_at = self.source[start].sent_at;
        let base = self.base;
        let stamp_anchor = self
            .action_anchors
            .entry((start, "sent-at"))
            .or_default()
            .clone();
        // Bot prompts get the same reaction/pin controls in their own hover
        // strip, instead of a floating pair drawn on top of these actions.
        let controls = (self.bot
            && (self.message_hovered(start) || self.controls_keep_open(start)))
        .then(|| self.decoration_controls(start, cx));
        div()
            .id(("prompt-actions", start))
            .absolute()
            .top_full()
            .right_0()
            .pt_1()
            .px_3()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered_prompt_actions = Some(start);
                } else if this.hovered_prompt_actions == Some(start) {
                    this.hovered_prompt_actions = None;
                }
                cx.notify();
            }))
            .flex()
            .items_center()
            .gap_1()
            .when_some(controls, |d, controls| d.child(controls))
            .child(
                response_actions::button(
                    start,
                    "bot-copy-message",
                    if copied { "Copied" } else { "Copy message" },
                    if copied { "check" } else { "response-copy" },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    this.copied = Some(start as u64);
                    cx.notify();
                })),
            )
            .when(
                !self.bot
                    && !self.side_question
                    && !self.streaming
                    && native_code_core::provider::Kind::parse(&self.provider)
                        .is_some_and(native_code_core::provider::supports_rewind)
                    && start >= base
                    && self
                        .source
                        .iter()
                        .rposition(|row| row.first && row.role == "user")
                        == Some(start),
                |d| {
                    d.child(
                        response_actions::button(
                            start,
                            "edit-last-message",
                            "Edit last message",
                            "pencil",
                            false,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(ResponseRequest::EditLastTurn { turn: start - base })
                        })),
                    )
                },
            )
            .when_some(sent_at, |d, at| {
                let label = dates::full_stamp(at);
                d.child(
                    div()
                        .id(("message-sent-at", start))
                        .debug_selector(|| "message-sent-at".into())
                        .ml_1()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(content(0.4))
                        .aria_label(label.clone())
                        .child(stamp_anchor.probe())
                        .child(native_code_core::response::local_clock(at))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            this.action_hover(start, "sent-at", *hovered, cx)
                        })),
                )
                .when(self.hovered_action == Some((start, "sent-at")), |d| {
                    d.child(
                        popover(
                            ("message-time-tooltip", start),
                            Anchor::Slot(stamp_anchor.clone()),
                        )
                        .side(Side::Top)
                        .padding(8.)
                        .child(div().text_size(px(12.)).child(label)),
                    )
                })
            })
            .into_any_element()
    }
    /// Whether the pointer is over any row of `message`, including its prompt
    /// action strip, which hangs outside the row's own hitbox.
    fn message_hovered(&self, message: usize) -> bool {
        self.hovered_prompt == Some(message)
            || self.hovered_prompt_actions == Some(message)
            || self.hovered_decorations == Some(message)
            || self.hover_rows.values().any(|row| row.message == message)
    }
    /// Whether the pointer is over the row that owns the message's
    /// decorations (or its prompt action strip). This decides when a plain
    /// message may mount its row, so hovering a WorkLine in the same message
    /// does not mount controls elsewhere and shift the message mid-click.
    fn decorations_owner_hovered(&self, message: usize) -> bool {
        self.hovered_prompt_actions == Some(message)
            || self.hovered_decorations == Some(message)
            || self
                .hover_rows
                .values()
                .any(|row| row.message == message && row.decorated)
    }
    /// `.transcript-turn:hover` shows the reply's actions; hovering a prompt
    /// shows only its own.
    fn bot_hover(
        &mut self,
        prompt: bool,
        start: usize,
        turn: usize,
        key: (usize, usize),
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if hovered {
            let decorated = self
                .rows
                .iter()
                .find(|row| row.key == key)
                .is_some_and(|row| {
                    row.last
                        && !self.document
                        && !self.inline_activity
                        && match self
                            .messages
                            .get(row.message)
                            .map(|message| message.role.as_str())
                        {
                            Some("user") => matches!(row.body, Body::Plain(_)),
                            Some("assistant") => matches!(row.body, Body::Markdown(_)),
                            _ => false,
                        }
                });
            self.hover_rows.insert(
                key,
                HoveredRow {
                    turn,
                    message: start,
                    prompt,
                    decorated,
                },
            );
            if prompt {
                self.hovered_prompt = Some(start);
            }
        } else {
            self.hover_rows.remove(&key);
            if prompt
                && self.hovered_prompt == Some(start)
                && !self
                    .hover_rows
                    .values()
                    .any(|row| row.prompt && row.message == start)
            {
                self.hovered_prompt = None;
            }
        }
        let current = if !prompt && hovered {
            Some(turn)
        } else {
            self.hovered_turn
                .map(|(t, _)| t)
                .filter(|t| {
                    self.hover_rows
                        .values()
                        .any(|row| !row.prompt && row.turn == *t)
                })
                .or_else(|| {
                    self.hover_rows
                        .values()
                        .find(|row| !row.prompt)
                        .map(|row| row.turn)
                })
        };
        // Classic chats only need their rows recorded for message hover; the
        // animated turn actions belong to Bot.
        if self.bot && current != self.hovered_turn.map(|(t, _)| t) {
            self.hovered_turn = current.map(|t| (t, Instant::now()));
        }
        cx.notify();
    }
    /// Measures the live turn's tail before the list lays it out, so growth
    /// the list follows is painted as an offset that eases away.
    fn update_follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let animated = self.streaming || self.follow.until.is_some_and(|until| now < until);
        if self.document || !self.visible || cx.reduce_motion() {
            self.follow = Follow::default();
            return;
        }
        if !self.list.is_following_tail() {
            // Hand the painted position to native scrolling once, like React's pause.
            self.list.scroll_by(px(-self.follow.offset));
            self.follow = Follow::default();
            return;
        }
        if self.viewport.size.width <= px(0.) {
            return;
        }
        let turn = self
            .source
            .iter()
            .rposition(|r| r.is_prompt())
            .map_or(0, |ix| ix + 1);
        let prompt = self.prompt_start(self.bot_group_start(turn));
        let group = self
            .messages
            .iter()
            .find(|m| m.start >= prompt)
            .map_or(0, |m| m.display_start);
        let tail = self.rows.len().saturating_sub(FOLLOW_ROWS);
        let baseline = group.max(tail);
        // Include the previous anchor for the handover to a new turn. Store only
        // the new group's baseline afterwards, so old turns aren't measured forever.
        let mut from = self
            .follow
            .measured
            .as_ref()
            .and_then(|m| m.rows.first())
            .and_then(|(key, _)| self.rows[..baseline].iter().position(|r| r.key == *key))
            .unwrap_or(baseline);
        let mut measured = FollowMeasure {
            viewport: self.viewport.size,
            bottom: self.viewport.bottom(),
            // These bounds belong to the previous layout until prepaint gives
            // us the current viewport, including the composer's new height.
            window_size: self
                .follow
                .measured
                .as_ref()
                .map_or_else(|| window.viewport_size(), |m| m.window_size),
            rows: Vec::new(),
            footer: 0.,
            slack: 0.,
        };
        for ix in from..self.rows.len() {
            let height = f32::from(self.measure_row_height(ix, window, cx));
            measured.rows.push((self.rows[ix].key, height));
        }
        if !self.bot {
            measured.footer = f32::from(self.footer_height(window, cx));
            let mut height = TOP_INSET
                + measured.footer
                + measured.rows.iter().map(|(_, height)| height).sum::<f32>();
            // A short tail can still belong to a long conversation. Measure
            // preceding rows only until the viewport is filled, so underflow
            // is exact without measuring the whole history on each frame.
            let mut leading = Vec::new();
            while from > 0 && height < f32::from(self.viewport.size.height) {
                from -= 1;
                let row_height = f32::from(self.measure_row_height(from, window, cx));
                height += row_height;
                leading.push((self.rows[from].key, row_height));
            }
            leading.reverse();
            leading.append(&mut measured.rows);
            measured.rows = leading;
            measured.slack = (f32::from(self.viewport.size.height) - height).max(0.);
        }
        // The spacer pins the prompt in native layout. A follow spring left
        // over from taller content must never paint it below that position.
        let prompt_overflow = self.anchor_row().and_then(|first| {
            if measured.footer > BOTTOM_INSET {
                Some(0.)
            } else if first >= from {
                Some(
                    (TOP_INSET
                        + BOTTOM_INSET
                        + measured.rows[first - from..]
                            .iter()
                            .map(|(_, height)| height)
                            .sum::<f32>()
                        - f32::from(self.viewport.size.height))
                    .max(0.),
                )
            } else {
                None
            }
        });
        let resized = self.follow.measured.as_ref().is_some_and(|m| {
            measured.resized_from(m) || (!self.bot && measured.viewport.height != m.viewport.height)
        });
        let shift = self.follow.measured.as_ref().map_or(0., |previous| {
            measured.shift_from(previous) - self.closing_shrink(&measured, previous)
        });
        measured.rows.drain(..baseline - from);
        self.follow.measured = Some(measured);
        if resized || prompt_overflow == Some(0.) || (!animated && shift.abs() > 0.) {
            self.follow.reset();
            return;
        }
        let mut elapsed = self
            .follow
            .last_frame
            .map_or(0., |at| now.duration_since(at).as_secs_f32() * 1000.)
            .min(64.);
        #[cfg(test)]
        if let Some(frame_elapsed) = self.follow.frame_elapsed {
            elapsed = frame_elapsed;
        }
        self.follow.last_frame = Some(now);
        if animated && shift.abs() > 0. {
            if self.follow.offset.abs() < 0.25 {
                elapsed = 0.;
            }
            if self.follow.offset.abs() < 0.25
                && self
                    .follow
                    .settled_at
                    .is_none_or(|at| now.duration_since(at).as_secs_f32() > 0.5)
            {
                self.follow.velocity = 0.;
                self.follow.growth = 0.;
                self.follow.last_step = Some(now);
            }
            self.follow.settled_at = None;
            self.follow
                .add_shift(shift, f32::from(self.viewport.size.height), self.bot);
        }
        if let Some(overflow) = prompt_overflow {
            self.follow.offset = self.follow.offset.min(overflow);
        }
        // As in React's measure/tick split, the first growth frame only
        // records distance. Sample its velocity after real frame time passes.
        if elapsed == 0. {
            return;
        }
        if self.follow.offset > 0. {
            let sample = self
                .follow
                .last_step
                .map_or(0., |at| now.duration_since(at).as_secs_f32() * 1000.)
                / SPRING_FRAME;
            let grown = self.follow.grown;
            self.follow.offset = self.follow.step(
                self.follow.offset,
                grown,
                elapsed / SPRING_FRAME,
                sample.min(60.),
                if self.bot {
                    CHAT_FOLLOW_MAX_SPEED
                } else {
                    f32::INFINITY
                },
            );
        } else {
            self.follow.offset *= (-elapsed / 85.).exp();
        }
        self.follow.grown = 0.;
        self.follow.last_step = Some(now);
        if self.follow.offset.abs() < 0.25 && self.follow.offset != 0. {
            self.follow.settle(now);
        }
    }
    /// Content is measured before layout; compensate for vertical layout once
    /// its actual bounds are known, before the list builds its painted rows.
    fn update_follow_viewport(&mut self, bounds: Bounds<Pixels>, window: &Window) -> bool {
        let Some(measured) = self.follow.measured.as_mut() else {
            return false;
        };
        let resized = measured.viewport.width != bounds.size.width
            || measured.window_size != window.viewport_size()
            || (!self.bot && measured.viewport.height != bounds.size.height);
        let shift = f32::from(measured.bottom - bounds.bottom());
        measured.viewport = bounds.size;
        measured.bottom = bounds.bottom();
        measured.window_size = window.viewport_size();
        if resized {
            self.follow.reset();
            // The old rows may wrap differently at the new width.
            self.follow.measured = None;
        } else if shift != 0. {
            let now = Instant::now();
            if self.streaming
                || self.follow.until.is_some_and(|until| now < until)
                || self.follow.offset.abs() >= 0.25
            {
                self.follow
                    .add_shift(shift, f32::from(bounds.size.height), self.bot);
            } else {
                self.follow.reset();
            }
        }
        resized
    }
    /// Height lost by rows easing closed, such as work folding behind its
    /// line. Their motion already eases it; following must not ease it again.
    fn closing_shrink(&self, measured: &FollowMeasure, previous: &FollowMeasure) -> f32 {
        if measured.resized_from(previous) {
            return 0.;
        }
        let before: HashMap<_, _> = previous.rows.iter().copied().collect();
        let shrink: f32 = measured
            .rows
            .iter()
            .filter(|(key, _)| self.motions.get(key).is_some_and(|m| !m.opening))
            .filter_map(|(key, height)| before.get(key).map(|old| height - old))
            .sum();
        // An anchored prompt's spacer absorbs closing height, so nothing
        // above moves. Only height beyond the spare space shifts the chat.
        // A top-aligned chat that starts fitting the viewport grows its slack
        // instead of its footer; count that absorbed height too, or closing
        // rows would appear to grow the chat back down.
        let spare = ((previous.footer - BOTTOM_INSET).max(0.) + previous.slack).max(0.)
            + (measured.slack - previous.slack).max(0.);
        if shrink < 0. {
            (shrink + spare).min(0.)
        } else {
            shrink
        }
    }
    fn footer_ix(&self) -> usize {
        self.rows.len()
    }
    /// Shows queued messages as bubbles at the end of the chat.
    pub(crate) fn set_pending(&mut self, pending: Vec<PendingMessage>, cx: &mut Context<Self>) {
        if self.pending == pending {
            return;
        }
        let now = Instant::now();
        let animate = self.visible && !cx.reduce_motion();
        for old in &self.pending {
            if !pending.iter().any(|p| p.id == old.id) {
                self.taken.push(TakenMessage {
                    text: old.text.clone(),
                    removed_at: now,
                    entrance: self.pending_entrances.get(&old.id).copied(),
                });
            }
        }
        self.taken
            .retain(|message| now.duration_since(message.removed_at).as_secs_f32() < 2.);
        let added: Vec<_> = pending
            .iter()
            .filter(|p| !self.pending.iter().any(|o| o.id == p.id))
            .map(|p| p.id.clone())
            .collect();
        self.pending = pending;
        if !self.pending.iter().any(|message| {
            message.error.is_none() && Some(&message.id) == self.submitted_bot_message.as_ref()
        }) {
            self.submitted_bot_message = None;
        }
        if animate {
            for id in added {
                if let Some(ix) = self.pending.iter().position(|p| p.id == id) {
                    self.pending_entrances
                        .insert(self.pending[ix].id.clone(), now);
                }
            }
            self.follow.until = Some(now + std::time::Duration::from_millis(1200));
        }
        let from = self.source.iter().rposition(|r| r.is_prompt()).unwrap_or(0);
        if self.source.is_empty() {
            self.rows.clear();
            self.messages.clear();
            self.expanded_delegations.clear();
            self.delegation_motions.clear();
            self.launch_motions.clear();
            self.job_motions.clear();
            self.push_pending(0);
            self.list.reset(self.rows.len() + 1);
            if self.list.is_following_tail() || self.rows.len() <= self.pending.len() {
                self.list.scroll_to_end();
            }
        } else {
            self.rebuild(from, cx);
        }
        cx.notify();
    }
    fn push_pending(&mut self, at: usize) {
        for i in 0..self.pending.len() {
            if Some(&self.pending[i].id) == self.submitted_bot_message.as_ref() {
                continue;
            }
            self.rows.push(UiRow {
                key: (at, 100_000 + i),
                body: Body::Pending(i),
                message: usize::MAX,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
    }
    /// Starting the provider precedes its new prompt. Until that prompt
    /// arrives, the previous answer remains a finished turn.
    fn bot_pending_joins_live_turn(&self) -> bool {
        self.streaming
            && self
                .source
                .iter()
                .rposition(Row::is_prompt)
                .is_some_and(|prompt| {
                    prompt >= self.live_start
                        && !bot_spoke(
                            &self.source,
                            self.bot_group_start(prompt + 1),
                            self.source.len(),
                        )
                })
    }
    /// Whether `at` sits in a completion run that continues the turn above,
    /// returning the turn that opens the group: groupBotChatTurns.
    fn bot_group_start(&self, mut turn: usize) -> usize {
        let mut visited = Vec::new();
        let group = loop {
            if let Some(group) = self.bot_groups.borrow().get(&turn).copied() {
                break group;
            }
            visited.push(turn);
            match self
                .turns
                .get(&turn)
                .and_then(|info| info.joined_turn)
                // A steer stays beside the prompt it joins only until the
                // Bot has replied in words; after that, the chat reads in order.
                .filter(|&root| {
                    root < turn && !bot_spoke(&self.source, root, prompt_start(&self.source, turn))
                })
                .or_else(|| bot_continues(&self.source, turn))
            {
                Some(previous) => turn = previous,
                None => break turn,
            }
        };
        let mut groups = self.bot_groups.borrow_mut();
        for turn in visited {
            groups.insert(turn, group);
        }
        group
    }
    fn bot_next_run_continues(&self, turn: usize, end: usize) -> bool {
        end < self.source.len()
            && self.bot_group_start(
                (end..self.source.len())
                    .find(|&at| !self.source[at].is_prompt())
                    .unwrap_or(self.source.len()),
            ) == self.bot_group_start(turn)
    }
    /// While a Bot works, its current step closes the running turn: as a card,
    /// or as the panel once opened. Added apart from the actions row so that a
    /// trailing note or card never hides it.
    fn push_live_step(&mut self) {
        if !self.bot || self.document || !self.show_activity || !self.streaming {
            return;
        }
        let Some(turn) = self.bot_live_group() else {
            return;
        };
        let end = self.bot_group_end(turn);
        // Only the live part of the group counts: a hidden notification prompt
        // can join a settled group whose older tools must not resurrect a step.
        let from = self.bot_group_start(turn).max(self.live_start).min(end);
        // There is no current step until this group has used a tool; before
        // that the header's ticker says it is thinking.
        if !self.source[from..end].iter().any(|row| row.role == "tool")
            || self
                .rows
                .iter()
                .any(|row| matches!(row.body, Body::Activity { turn: shown } if shown == turn))
        {
            return;
        }
        let Some(message) = self
            .messages
            .iter()
            .rposition(|message| message.turn == turn && message.role != "user")
        else {
            return;
        };
        let body = if self.activity_open.contains(&turn) {
            Body::Activity { turn }
        } else {
            Body::LiveStep { turn }
        };
        self.rows.push(UiRow {
            // Shares the panel's key, so opening it swaps in place.
            key: (turn, usize::MAX),
            body,
            message,
            first: false,
            last: false,
            work: false,
            work_tail: false,
            thought_phase: None,
        });
    }
    /// Streams a live card in the chat for each background task the provider
    /// yielded while it still runs, in every chat.
    fn push_running_jobs(&mut self) {
        let at = self.source.len();
        for (i, _) in self.running_jobs.iter().enumerate() {
            self.rows.push(UiRow {
                key: (at, 90_000 + i),
                body: Body::RunningJob(i),
                message: usize::MAX,
                first: false,
                last: false,
                work: false,
                work_tail: false,
                thought_phase: None,
            });
        }
    }
    pub(crate) fn set_running_jobs(
        &mut self,
        tasks: Vec<native_code_core::provider::BackgroundTask>,
        cx: &mut Context<Self>,
    ) {
        if self.running_jobs == tasks {
            return;
        }
        self.running_jobs = tasks;
        if self.source.is_empty() {
            self.rows.clear();
            self.push_pending(0);
            self.push_running_jobs();
            self.list.reset(self.rows.len() + 1);
        } else {
            let from = self.source.iter().rposition(Row::is_prompt).unwrap_or(0);
            self.rebuild(from, cx);
        }
        cx.notify();
    }
    /// The first row of the prompt block that opens `turn`.
    fn prompt_start(&self, turn: usize) -> usize {
        prompt_start(&self.source, turn)
    }
    /// groupBotTurnItems: prose stays in the activity trail while its run is
    /// live, and when later work in the run follows it.
    fn bot_prose_hidden(&self, at: usize) -> bool {
        let end = (at + 1..self.source.len())
            .find(|&i| self.source[i].is_prompt())
            .unwrap_or(self.source.len());
        let turn = self.source[..at]
            .iter()
            .rposition(Row::is_prompt)
            .map_or(0, |prompt| prompt + 1);
        let internal = turn > 0 && self.source[turn - 1].role == "bot-system";
        // A direct reply keeps its opening sentence for the conversation.
        // Notification runs keep all commentary in activity and show only
        // their final message. Every Bot message appears whole.
        let start = self.source[..=at]
            .iter()
            .rposition(|r| r.first)
            .unwrap_or(at);
        let complete = (start + 1..self.source.len()).any(|i| self.source[i].first)
            || !(self.streaming && start >= self.live_start);
        if !internal
            && self.source[turn..start]
                .iter()
                .all(|r| !r.first || r.role == "reasoning" || progress::is_note(r))
        {
            return !complete;
        }
        // Starting a request precedes delivery of its prompt. History remains
        // settled during that gap, even though it is still the source's tail.
        (self.streaming && at >= self.live_start && end == self.source.len())
            || (self.source.get(end).is_some_and(|row| row.role == "user")
                && self.bot_next_run_continues(turn, end))
            || self.source[at + 1..end].iter().any(|r| {
                r.first
                    && (matches!(r.role.as_str(), "tool" | "reasoning")
                        || (internal && r.role == "assistant"))
            })
    }
    /// The cards the searches from the turn around `from` onwards share. Only
    /// what the reader sees between two searches keeps them apart: jobs,
    /// thoughts, other tools and folded or hidden prose do not.
    fn web_search_groups(&self, from: usize) -> WebSearchGroups {
        let mut groups = WebSearchGroups::default();
        let mut turn = self.source[..from.min(self.source.len())]
            .iter()
            .rposition(Row::is_prompt)
            .map_or(0, |prompt| prompt + 1);
        while turn < self.source.len() {
            let end = (turn..self.source.len())
                .find(|&at| self.source[at].is_prompt())
                .unwrap_or(self.source.len());
            let start = turn.max(self.history_start).min(end);
            let searches = self.facts[start.min(self.facts.len())..end.min(self.facts.len())]
                .iter()
                .flatten()
                .filter(|facts| facts.web_search.is_some())
                .count();
            if searches > 1 {
                groups.add_turn(&self.web_search_steps(turn, start, end));
            }
            turn = end + 1;
        }
        groups
    }
    /// The searches in `start..end`, with `None` wherever something the
    /// reader sees stands between them.
    fn web_search_steps(
        &self,
        turn: usize,
        start: usize,
        end: usize,
    ) -> Vec<Option<tools::web::WebSearchItem>> {
        let fold =
            (self.fold_work && !self.bot && !self.work_folds.get(&turn).copied().unwrap_or(false))
                .then(|| {
                    (turn..end).rev().find(|&at| {
                        self.source[at].role == "assistant"
                            && self.source[at].first
                            && self.answer_visible(at)
                    })
                })
                .flatten()
                .filter(|&answer| phases::any_work(&self.source[turn..answer]));
        let mut steps = Vec::new();
        for at in (start..end).filter(|&at| self.source[at].first) {
            let row = &self.source[at];
            let seen = match row.role.as_str() {
                "tool" => {
                    let Some(facts) = self.facts.get(at).and_then(|facts| facts.as_deref()) else {
                        continue;
                    };
                    if let Some(search) = &facts.web_search {
                        steps.push(Some(tools::web::WebSearchItem {
                            at,
                            call: facts.call.clone(),
                            facts: search.clone(),
                        }));
                        continue;
                    }
                    facts.is_web_card() || facts.is_image_card()
                }
                "reasoning"
                | "bot-document"
                | "bot-launch"
                | native_code_core::transcript::attachments::ROLE => false,
                "interjection" => {
                    serde_json::from_str::<native_code_core::transcript::Interjection>(&row.text)
                        .is_ok_and(|note| !note.is_hidden_marker() && !note.card().is_job())
                }
                "visual"
                | "bot-card"
                | "bot-note"
                | "remote-plan"
                | native_code_core::artifacts::ROLE => !progress::is_note(row),
                role => {
                    fold.is_none_or(|answer| at >= answer)
                        && !(self.bot
                            && role == "assistant"
                            && (row.text.trim().starts_with("<reaction>")
                                || self.bot_prose_hidden(at)))
                        && self.source[at..end]
                            .iter()
                            .enumerate()
                            .take_while(|(offset, row)| *offset == 0 || !row.first)
                            .any(|(_, row)| !row.text.trim().is_empty())
                }
            };
            if seen {
                steps.push(None);
            }
        }
        steps
    }
    /// Whether a search drawn before message `message_ix`, in the turn that
    /// message belongs to, no longer matches the card it should share.
    fn web_cards_stale(&self, message_ix: usize, turn: usize, groups: &WebSearchGroups) -> bool {
        self.messages[..message_ix]
            .iter()
            .enumerate()
            .rev()
            .take_while(|(_, message)| message.start >= turn)
            .filter(|(_, message)| {
                self.facts
                    .get(message.start)
                    .and_then(|facts| facts.as_deref())
                    .is_some_and(|facts| facts.web_search.is_some())
            })
            .any(|(ix, message)| {
                let shown = self
                    .rows
                    .iter()
                    .skip(message.display_start)
                    .take_while(|row| row.message == ix)
                    .find_map(|row| match &row.body {
                        Body::Tool { web_group, .. } => Some(web_group.as_ref()),
                        _ => None,
                    });
                let expected =
                    (!groups.absorbed(message.start)).then(|| groups.cards.get(&message.start));
                shown != expected
            })
    }
    /// The live state of the sessions this Bot launched, for their cards.
    /// Entries for launch cards whose session is not tracked by a roster stay
    /// as last computed instead of dropping their live state.
    pub(crate) fn set_launches(
        &mut self,
        mut launches: HashMap<i64, LaunchView>,
        cx: &mut Context<Self>,
    ) {
        let ids = self.launch_ids();
        for id in ids {
            if !launches.contains_key(&id)
                && let Some(previous) = self.launches.get(&id)
            {
                launches.insert(id, previous.clone());
            }
        }
        if self.launches != launches {
            let structure_changed = self.launches.len() != launches.len()
                || self.launches.keys().any(|id| !launches.contains_key(id));
            self.launches = launches;
            if structure_changed {
                self.rebuild(0, cx);
            } else {
                cx.notify();
            }
            self.sync_launch_ticker(cx);
        }
    }
    /// Keep elapsed labels moving while a launched thread is working, even
    /// when the caller is not streaming and reduced motion disables pulses.
    fn sync_launch_ticker(&mut self, cx: &mut Context<Self>) {
        let working = self
            .launches
            .values()
            .any(|launch| launch.state == "working");
        if !working || self.launch_ticker {
            return;
        }
        self.launch_ticker = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                let keep = this
                    .update(cx, |this, cx| {
                        let keep = this
                            .launches
                            .values()
                            .any(|launch| launch.state == "working");
                        if keep && this.visible && crate::pulse::app_active(cx) {
                            cx.notify_paint();
                        }
                        if !keep {
                            this.launch_ticker = false;
                        }
                        keep
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }
    #[cfg(test)]
    pub(crate) fn launch_view_for_test(&self, id: i64) -> Option<&LaunchView> {
        self.launches.get(&id)
    }
    #[cfg(test)]
    pub(crate) fn launch_card_count(&self, id: i64) -> usize {
        self.rows
            .iter()
            .filter(|row| matches!(row.body, Body::Launch(found) if found == id))
            .count()
    }
    /// The launched-session ids currently drawn as cards in this transcript.
    pub(crate) fn launch_ids(&self) -> Vec<i64> {
        let mut ids = Vec::new();
        for row in &self.rows {
            if let Body::Launch(id) = row.body
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        ids
    }
    fn launch_card_motion(
        &mut self,
        id: i64,
        state: &str,
        now: Instant,
        reduce_motion: bool,
    ) -> crate::bots::cards::DelegationMotion {
        let settled_at = now
            .checked_sub(std::time::Duration::from_secs(1))
            .unwrap_or(now);
        let status = state.to_owned();
        let entry = self
            .launch_motions
            .entry(id)
            .or_insert_with(|| DelegationCardState {
                born: if reduce_motion { settled_at } else { now },
                status: status.clone(),
                status_born: None,
            });
        if entry.status != status {
            entry.status = status;
            entry.status_born = (!reduce_motion).then_some(now);
        }
        if reduce_motion {
            entry.born = settled_at;
            entry.status_born = None;
            return crate::bots::cards::DelegationMotion::default();
        }
        let entered = entry.entered_at(now);
        let status_t = entry.status_at(now);
        crate::bots::cards::DelegationMotion {
            entered: crate::reveal::bezier(entered, 0.22, 1., 0.36, 1.),
            status: status_t.map(|t| crate::reveal::bezier(t, 0.2, 0.8, 0.2, 1.)),
            animating: entry.animating_at(now),
        }
    }
    fn launch_row(&mut self, ix: usize, id: i64, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (top, bottom) = self.bot_card_spacing(ix);
        let view = self.launches.get(&id).cloned();
        let state = view.as_ref().map_or("", |view| view.state);
        let now = Instant::now();
        let motion = self.launch_card_motion(id, state, now, cx.reduce_motion());
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(
                div()
                    .relative()
                    .w_full()
                    .max_w(px(COLUMN))
                    .px(px(COLUMN_PAD))
                    .pt(px(top))
                    .pb(px(bottom))
                    .child(crate::bots::cards::launch(id, view.as_ref(), motion, cx)),
            )
            .into_any_element()
    }
    fn bot_card_spacing(&self, ix: usize) -> (f32, f32) {
        let is_card = |row: &UiRow| matches!(row.body, Body::Launch(_) | Body::BotCard(_));
        let top = if ix > 0 && is_card(&self.rows[ix - 1]) {
            0.
        } else {
            4.
        };
        // The chat layout's reply bubble pads its text inside its own surface,
        // so a card must leave the full gap before it; only plain prose
        // carries its own leading gap. Adjacent cards keep one 12px gap (the
        // next card's top is zero) and never double margins.
        let bottom = match self.rows.get(ix + 1) {
            Some(row) if matches!(row.body, Body::Markdown(_)) && !self.chat_layout => 0.,
            _ => 12.,
        };
        (top, bottom)
    }
    /// A queued message's bubble, as UserMessageBlock draws one, with its
    /// delivery line when it could not be sent.
    fn pending_row(&mut self, ix: usize, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(message) = self.pending.get(ix).cloned() else {
            return div().into_any_element();
        };
        let stacked = self
            .pending
            .get(ix + 1)
            .is_some_and(|next| !dates::opens_stretch(next.sent_at, message.sent_at));
        let thinking = ix + 1 == self.pending.len()
            && !self.bot_pending_joins_live_turn()
            && self.pending.first().is_some_and(|message| {
                message.error.is_none()
                    && message.delivery != native_code_core::delivery::DeliveryStatus::Delivered
            });
        let (mut opacity, mut rise) = (1., 0.);
        if let Some(born) = self.pending_entrances.get(&message.id)
            && !cx.reduce_motion()
        {
            let t = crate::reveal::bezier(
                (born.elapsed().as_secs_f32() / 0.36).min(1.),
                0.22,
                1.,
                0.36,
                1.,
            );
            opacity = t;
            rise = 16. * (1. - t);
        }
        let retry = message.id.clone();
        let discard = message.id.clone();
        let attachments = attachments::Attachment::from_paths(&message.attachments);
        let attachment_body = (!attachments.is_empty())
            .then(|| self.attachment_row(&attachments, &format!("pending-{}", message.id), cx));
        let bubble_fill = self.bubble_fill();
        let bubble_ink = self.bubble_ink();
        div()
            .id(SharedString::from(format!("bot-pending-{}", message.id)))
            .debug_selector(|| "bot-pending-message".into())
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .opacity(opacity)
            .children(self.pending_separator(ix))
            .child(
                div()
                    .relative()
                    .top(px(rise))
                    .w_full()
                    .max_w(px(COLUMN))
                    .min_w_0()
                    .pl(px(56.))
                    .pr(px(COLUMN_PAD))
                    .pt_1()
                    .pb(px(if stacked { 0. } else { 20. }))
                    .flex()
                    .flex_col()
                    .items_end()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .child(
                        div()
                            .relative()
                            .max_w(px(576.))
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .px_3()
                            .py_2()
                            .text_color(bubble_ink)
                            .child(
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, _, window, _| {
                                        let radius = if bounds.size.height <= px(37.) {
                                            f32::from(bounds.size.height) * 0.5
                                        } else {
                                            18.
                                        };
                                        window.paint_quad(
                                            gpui::fill(bounds, bubble_fill)
                                                .corner_radii(px(radius)),
                                        );
                                    },
                                )
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full(),
                            )
                            .children(attachment_body.map(|body| {
                                div()
                                    .when(!message.text.is_empty(), |d| d.mb_2())
                                    .child(body)
                            }))
                            .when(!message.text.is_empty(), |d| {
                                let status = (message.error.is_none()
                                    && message.delivery
                                        != native_code_core::delivery::DeliveryStatus::Delivered)
                                    .then(|| {
                                        use native_code_core::delivery::{
                                            DeliveryStatus, SendMode,
                                        };
                                        let (glyph, label) =
                                            if message.delivery == DeliveryStatus::Steered {
                                                ("queue-steer", "Steered")
                                            } else if matches!(
                                                message.mode,
                                                SendMode::Auto | SendMode::Steer
                                            ) {
                                                ("queue-steer", "Steer queued")
                                            } else {
                                                ("queue-list", "Queued")
                                            };
                                        (glyph, label)
                                    });
                                d.child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(message.text.clone())
                                        .when_some(status, |bubble, (glyph, label)| {
                                            bubble.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "bot-pending-status-{}",
                                                        message.id
                                                    )))
                                                    .debug_selector(|| "bot-pending-status".into())
                                                    .flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .text_size(px(10.5))
                                                    .line_height(px(14.))
                                                    .text_color(content(0.5))
                                                    .child(
                                                        icon(glyph, 11.).text_color(content(0.5)),
                                                    )
                                                    .child(label),
                                            )
                                        }),
                                )
                            }),
                    )
                    .when_some(message.error.clone(), |d, error| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .pt_1()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(content(0.5))
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "bot-pending-error-{}",
                                            message.id
                                        )))
                                        .role(Role::Alert)
                                        .child(format!("Not sent · {error}")),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "bot-pending-retry-{retry}"
                                        )))
                                        .role(Role::Button)
                                        .rounded(px(4.))
                                        .px_1()
                                        .py(px(2.))
                                        .text_color(content(0.7))
                                        .hover(|s| s.bg(content(0.08)))
                                        .child("Retry")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(BotResponseAction::Queue {
                                                id: retry.clone(),
                                                remove: false,
                                            })
                                        })),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!(
                                            "bot-pending-discard-{discard}"
                                        )))
                                        .role(Role::Button)
                                        .rounded(px(4.))
                                        .px_1()
                                        .py(px(2.))
                                        .text_color(content(0.7))
                                        .hover(|s| s.bg(content(0.08)))
                                        .child("Discard")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(BotResponseAction::Queue {
                                                id: discard.clone(),
                                                remove: true,
                                            })
                                        })),
                                ),
                        )
                    }),
            )
            .when(thinking, |d| {
                d.child(
                    div()
                        .w_full()
                        .max_w(px(COLUMN))
                        .min_w_0()
                        .px(px(COLUMN_PAD))
                        .child(self.bot_header(self.source.len(), Some("Thinking…".into()), cx)),
                )
            })
            .into_any_element()
    }
    /// isCompactFollowUp: the next message is the user's too, directly or
    /// past a reply that was only a reaction, so it stacks onto this one.
    fn stacks_on_next(&self, start: usize) -> bool {
        let mut at = start + 1;
        while at < self.source.len() && !self.source[at].first {
            at += 1;
        }
        if let Some(next) =
            (at..self.source.len()).find(|&i| self.source[i].first && self.source[i].is_prompt())
            && self.source[next].role == "user"
            && self.bot_next_run_continues(at, next)
        {
            return !self.bot_opens_stretch(next);
        }
        if let Some(message) = self
            .pending
            .iter()
            .find(|message| Some(&message.id) != self.submitted_bot_message.as_ref())
            && self.bot_pending_joins_live_turn()
            && self
                .source
                .iter()
                .rposition(Row::is_prompt)
                .is_some_and(|prompt| prompt < at)
            && !dates::opens_stretch(message.sent_at, self.source[start].sent_at)
        {
            return true;
        }
        while let Some(row) = self.source.get(at) {
            if row.is_prompt() {
                return !self.bot_opens_stretch(at);
            }
            let end = (at + 1..self.source.len())
                .find(|&i| self.source[i].first)
                .unwrap_or(self.source.len());
            let text: String = self.source[at..end]
                .iter()
                .map(|r| r.text.as_str())
                .collect();
            if !(row.role == "assistant" && text.trim().starts_with("<reaction>")) {
                return false;
            }
            at = end;
        }
        false
    }
    /// Motions a person started: these run at the display's full rate.
    fn chat_animating(&self) -> bool {
        !self.entrances.is_empty()
            || !self.pending_entrances.is_empty()
            || self.reactions.values().any(|(_, born)| born.is_some())
            || self
                .hovered_turn
                .is_some_and(|(_, since)| since.elapsed().as_secs_f32() < HOVER_FADE)
    }
    /// Motion the stream drives: words revealing and fading in and the tail
    /// easing after growth. Only while one is under way, never for as long as
    /// the provider is busy: a stalled stream must not keep redrawing.
    fn stream_animating(&self, now: Instant) -> bool {
        self.reveals.values().any(|r| r.active(now)) || self.follow.offset.abs() >= 0.25
    }
    fn action_hover(
        &mut self,
        turn: usize,
        action: &'static str,
        hovered: bool,
        cx: &mut Context<Self>,
    ) {
        if hovered {
            self.hovered_action = Some((turn, action));
        } else if self.hovered_action == Some((turn, action)) {
            self.hovered_action = None;
        }
        cx.notify();
    }
    /// The live tool's own words for what it is doing, so the streaming
    /// indicator names the running call instead of saying "Working…".
    fn running_tool_label(&self) -> String {
        let turn = self
            .source
            .iter()
            .rposition(Row::is_prompt)
            .map_or(0, |at| at + 1);
        let tool = (turn..self.source.len())
            .rev()
            .find(|&at| self.source[at].first && self.source[at].role == "tool")
            .and_then(|at| self.facts.get(at).and_then(|facts| facts.as_deref()));
        match tool {
            Some(facts) if facts.call.state == ToolState::Running => {
                let status = tool_status(&facts.call);
                if status.ends_with('…') {
                    status
                } else {
                    format!("{status}…")
                }
            }
            _ => "Working…".to_string(),
        }
    }
    fn response_actions(
        &mut self,
        turn: usize,
        message_start: usize,
        complete: bool,
        before_user: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        if !complete {
            // Reserve the action gap while the ticker works in the header.
            let height = if self.bot {
                if before_user { 24. } else { 28. }
            } else {
                38.
            };
            if self.bot {
                let height = if self.live_card == Some(turn) {
                    4.
                } else {
                    height
                };
                return div().h(px(height)).into_any_element();
            }
            let latest = self
                .source
                .iter()
                .rev()
                .find(|row| row.first)
                .map(|row| row.role.as_str());
            let label = match latest {
                Some("assistant") => "Streaming…".to_string(),
                Some("reasoning") => "Thinking…".to_string(),
                Some("tool") => self.running_tool_label(),
                _ => "Working…".to_string(),
            };
            let spinner = (!cx.reduce_motion()).then(|| {
                crate::session_mark::spinner(
                    gpui::SharedString::from(format!("streaming-spinner-{turn}")),
                    crate::pulse::Rate::Smooth,
                )
            });
            return div()
                .id(gpui::SharedString::from(format!(
                    "streaming-indicator-{turn}"
                )))
                .debug_selector(move || format!("streaming-indicator-{turn}"))
                .h(px(height))
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .pt(px(6.))
                .when_some(spinner, |d, spinner| {
                    d.child(
                        div()
                            .size(px(12.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(spinner),
                    )
                })
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(content(0.68))
                        .child(if cx.reduce_motion() {
                            div().child(label).into_any_element()
                        } else {
                            // The live label shimmers like the work headers.
                            crate::activity::shimmer(
                                label.to_string(),
                                self.started.map_or(0., |s| s.elapsed().as_secs_f32()),
                            )
                        }),
                )
                .into_any_element();
        }
        let output = self.response_prose(turn);
        if self.bot {
            return self.bot_actions(turn, message_start, output, before_user, cx);
        }
        let copied = self.copied_response.is_some_and(|(id, _)| id == turn);
        let saved = self.todo_feedback.get(&turn).is_some_and(|r| r.is_ok());
        let pending = self.todo_pending.contains(&turn);
        let info = self.turns.get(&turn).cloned().unwrap_or_default();
        let metrics = info.metrics.filter(|m| m.reported());
        // Reserve the full icon strip before the sibling clock is laid out.
        // Intrinsic flex measurement otherwise reports only its widest button.
        let strip_width = if output.is_empty() { 14. } else { 44. }
            + if self.side_question { 0. } else { 52. }
            + if metrics.is_some() { 29. } else { 0. };
        let mut actions = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .flex_shrink_0()
            .w(px(strip_width));
        if !output.is_empty() {
            let copy_label = if copied { "Copied" } else { "Copy response" };
            let anchor = self
                .action_anchors
                .entry((turn, "copy"))
                .or_default()
                .clone();
            let text = output.clone();
            actions = actions.child(
                response_actions::button(
                    turn,
                    "response-copy",
                    copy_label,
                    if copied { "check" } else { "response-copy" },
                    false,
                )
                .ml(px(-4.))
                .child(anchor.probe())
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.action_hover(turn, "copy", *hovered, cx)
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    let born = Instant::now();
                    this.copied_response = Some((turn, born));
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(2))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            if this.copied_response == Some((turn, born)) {
                                this.copied_response = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                })),
            );
            let anchor = self
                .action_anchors
                .entry((turn, "note"))
                .or_default()
                .clone();
            actions = actions.child(
                response_actions::button(
                    turn,
                    "response-note",
                    if saved {
                        "Saved to To-dos"
                    } else if pending {
                        "Saving to-do…"
                    } else {
                        "Save as to-do"
                    },
                    if saved { "check" } else { "response-note" },
                    false,
                )
                .when(pending, |d| d.opacity(0.4))
                .child(anchor.probe())
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.action_hover(turn, "note", *hovered, cx)
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.todo_pending.insert(turn) {
                        this.todo_feedback.remove(&turn);
                        cx.emit(ResponseRequest::SaveTodo {
                            turn,
                            text: output.clone(),
                            selection: false,
                        });
                        cx.notify();
                    }
                })),
            );
        } else {
            actions = actions.child(icon("check", 14.).text_color(content(0.4)));
        }
        for (action, label, glyph, kind) in [
            (
                "handoff",
                "Handoff",
                "response-handoff",
                native_code_core::response::TransferKind::Handoff,
            ),
            (
                "opinion",
                "Second opinion",
                "response-opinion",
                native_code_core::response::TransferKind::SecondOpinion,
            ),
        ]
        .into_iter()
        .filter(|_| !self.side_question)
        {
            let anchor = self
                .action_anchors
                .entry((turn, action))
                .or_default()
                .clone();
            let click_anchor = anchor.clone();
            let active = self.target_action == Some((turn, kind));
            actions = actions.child(
                response_actions::button(turn, glyph, label, glyph, active)
                    .aria_expanded(active)
                    .child(anchor.probe())
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.action_hover(turn, action, *hovered, cx)
                    }))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ResponseRequest::Target {
                            turn,
                            kind,
                            anchor: click_anchor.clone(),
                        })
                    })),
            );
        }
        if metrics.is_some() {
            let anchor = self
                .action_anchors
                .entry((turn, "metrics"))
                .or_default()
                .clone();
            actions = actions.child(
                response_actions::button(
                    turn,
                    "response-metrics",
                    "Turn metrics",
                    "response-metrics",
                    false,
                )
                .role(Role::Image)
                .ml(px(3.))
                .child(anchor.probe())
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.action_hover(turn, "metrics", *hovered, cx)
                })),
            );
        }
        let dot = || {
            div()
                .size(px(3.))
                .flex_shrink_0()
                .rounded_full()
                .bg(content(0.25))
        };
        let mut row = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .pt(px(4.))
            .pb(px(12.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(content(0.4))
            .child(actions)
            .when_some(info.completed_at, |d, time| {
                d.child(dot()).child(
                    div()
                        .flex_shrink_0()
                        .text_color(content(0.35))
                        .child(native_code_core::response::local_clock(time)),
                )
            });
        if let Some(Err(error)) = self.todo_feedback.get(&turn) {
            row = row.child(
                div()
                    .id(("todo-save-error", turn))
                    .role(Role::Alert)
                    .text_size(px(11.))
                    .child(format!("Could not save to-do. {error}")),
            );
        }
        if let Some((hover_turn, action)) = self.hovered_action
            && hover_turn == turn
        {
            let (headline, detail) = match action {
                "copy" => (if copied { "Copied" } else { "Copy response" }.into(), None),
                "note" => (
                    if saved {
                        "Saved to To-dos"
                    } else {
                        "Save as to-do"
                    }
                    .into(),
                    None,
                ),
                "handoff" => ("Handoff".into(), None),
                "opinion" => ("Second opinion".into(), None),
                _ => {
                    let metrics = metrics.unwrap_or_default();
                    let mut summary = Vec::new();
                    if let Some(hit) = metrics.cache_hit_percent {
                        summary.push(format!("Cache hit {hit:.0}%"));
                    }
                    if info.duration_ms > 0 && metrics.output_tokens > 0 {
                        summary.push(format!(
                            "Output {:.0} tok/s",
                            metrics.output_tokens as f64 / (info.duration_ms as f64 / 1000.)
                        ));
                    }
                    let headline = if summary.is_empty() {
                        "Turn tokens".into()
                    } else {
                        summary.join(" · ")
                    };
                    let detail = [
                        (metrics.input_tokens, "input"),
                        (metrics.output_tokens, "output"),
                        (metrics.cache_read_tokens, "cached"),
                    ]
                    .into_iter()
                    .filter(|(n, _)| *n > 0)
                    .map(|(n, label)| {
                        format!("{} {label}", native_code_core::context::format_tokens(n))
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                    (headline, Some(detail))
                }
            };
            if let Some(anchor) = self.action_anchors.get(&(turn, action)) {
                row = row.child(
                    popover(("response-tooltip", turn), Anchor::Slot(anchor.clone()))
                        .side(Side::Top)
                        .max_width(if action == "metrics" { 300. } else { 240. })
                        .padding(8.)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(content(1.))
                                .child(headline)
                                .when_some(detail, |d, detail| {
                                    d.child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(content(0.5))
                                            .child(detail),
                                    )
                                }),
                        ),
                );
            }
        }
        row.into_any_element()
    }
    pub(crate) fn new() -> Self {
        Self {
            selection: Default::default(),
            selection_focus: None,
            links: Default::default(),
            work_item_cards: Default::default(),
            source: Vec::new(),
            facts: Vec::new(),
            activity: None,
            turn_cache: HashMap::new(),
            source_bytes: 0,
            attachment_images: HashMap::new(),
            visuals: HashMap::new(),
            latest_visuals: HashMap::new(),
            visual_state: HashMap::new(),
            store: None,
            artifact_cards: HashMap::new(),
            image_cards: HashMap::new(),
            web_cards: HashMap::new(),
            placed: HashSet::new(),
            published: HashMap::new(),
            history_position: None,
            history_start: 0,
            history_loading: false,
            history_requested: false,
            base: 0,
            history_before: None,
            window_before: None,
            history_pager: None,
            history_failed: false,
            history_search: None,
            prepared_parsers: HashMap::new(),
            bot: false,
            bot_groups: Default::default(),
            bot_look: None,
            unread_from: None,
            hovered_turn: None,
            hovered_prompt: None,
            hovered_prompt_actions: None,
            hovered_decorations: None,
            hover_rows: HashMap::new(),
            entrances: HashMap::new(),
            reactions: HashMap::new(),
            chat_meta: Default::default(),
            message_menu: None,
            reaction_palette: None,
            reaction_anchors: HashMap::new(),
            highlighted_message: None,
            pending_jump: None,
            follow: Follow::default(),
            pending: Vec::new(),
            submitted_bot_message: None,
            saved_draft: None,
            taken: Vec::new(),
            pending_entrances: HashMap::new(),
            expanded_delegations: HashSet::new(),
            delegation_motions: HashMap::new(),
            launch_motions: HashMap::new(),
            job_motions: HashMap::new(),
            launches: HashMap::new(),
            running_jobs: Vec::new(),
            launch_ticker: false,
            started_at: Instant::now(),
            frame_now: Instant::now(),
            measurements: Default::default(),
            markdown_cache: Default::default(),
            messages: Vec::new(),
            rows: Vec::new(),
            streaming: false,
            perf_scroll: Default::default(),
            chat_layout: true,
            anchor_prompts: true,
            smooth_reveal: true,
            live_steps: false,
            fold_work: true,
            tool_timings: HashMap::new(),
            text_scale: 1.,
            search_match: None,
            highlights: HashMap::new(),
            highlighting: HashSet::new(),
            highlight_queue: VecDeque::new(),
            highlight_active: false,
            highlight_epoch: 0,
            highlight_order: VecDeque::new(),
            highlight_bytes: 0,
            copied: None,
            copied_detail: None,
            copied_response: None,
            todo_pending: HashSet::new(),
            todo_feedback: HashMap::new(),
            action_anchors: HashMap::new(),
            hovered_action: None,
            phase_tiles: HashMap::new(),
            work_tiles: HashMap::new(),
            target_action: None,
            document: false,
            embedded: false,
            inline_activity: false,
            show_activity: true,
            activity_open: HashSet::new(),
            progress_open: HashSet::new(),
            live_card: None,
            activity_panels: HashMap::new(),
            side_question: false,
            file_link_base: None,
            expanded: HashSet::new(),
            agent_panels: Default::default(),
            expanded_prompts: HashSet::new(),
            clamped_prompts: HashSet::new(),
            phases: HashMap::new(),
            phase_toggle: None,
            phase_layouts: HashMap::new(),
            phase_scrolls: HashMap::new(),
            windowed_phases: HashSet::new(),
            phase_max_height: px(280.),
            work_folds: HashMap::new(),
            reveals: HashMap::new(),
            live_start: 0,
            motions: HashMap::new(),
            reflow: Default::default(),
            frame_scheduled: false,
            last_motion_frame: None,
            visible: true,
            viewport: Bounds::default(),
            anchor_turn: None,
            prompt_rise: None,
            prompt_rise_pending: false,
            burst: None,
            introduced_prompt: None,
            show_jump: false,
            commit_files: HashMap::new(),
            copied_commit: None,
            jump_beside_pill: false,
            jump_anchor: Default::default(),
            scroll_bound: false,
            fold_targets: HashMap::new(),
            step_queue: HashMap::new(),
            seen_steps: HashSet::new(),
            turns: HashMap::new(),
            provider: "codex".into(),
            model: "Codex".into(),
            active_provider_turn_id: None,
            started: None,
            elapsed: HashMap::new(),
            outline: outline::Outline::default(),
            list: {
                // The trailing item holds the viewport's bottom padding and,
                // after a send, the unused part of the current turn's min-height.
                let list = ListState::new(1, ListAlignment::Top, px(320.));
                list.set_follow_mode(FollowMode::Tail);
                list
            },
            rendered: 0,
            render_passes: 0,
            #[cfg(test)]
            rebuild_passes: 0,
            #[cfg(test)]
            tail_rebuilds: 0,
        }
    }
    pub(crate) fn apply_preferences(
        &mut self,
        p: &crate::settings::Preferences,
        cx: &mut Context<Self>,
    ) {
        let chat = p.transcript_layout == "chat" || self.bot;
        let anchor_prompts = p.anchor_prompts && !self.bot;
        let text_scale = p.chat_text_scale_factor();
        if self.chat_layout == chat
            && self.anchor_prompts == anchor_prompts
            && self.smooth_reveal == p.paced_reveal
            && self.live_steps == p.show_live_steps
            && self.fold_work == p.fold_finished_work
            && self.show_activity == p.show_bot_activity
            && (self.text_scale - text_scale).abs() < f32::EPSILON
        {
            return;
        }
        if self.show_activity && !p.show_bot_activity {
            let open: Vec<usize> = self.activity_open.drain().collect();
            for turn in open {
                if let Some(view) = self.activity_panels.get(&turn).cloned() {
                    view.update(cx, |view, cx| {
                        if view.streaming {
                            view.streaming(false, cx);
                        }
                    });
                }
            }
        }
        self.show_activity = p.show_bot_activity;
        self.live_steps = p.show_live_steps;
        self.fold_work = p.fold_finished_work;
        self.chat_layout = chat;
        self.anchor_prompts = anchor_prompts;
        self.smooth_reveal = p.paced_reveal;
        self.text_scale = text_scale;
        self.measurements.clear();
        if !self.anchor_prompts {
            self.anchor_turn = None;
        }
        if !self.smooth_reveal {
            for reveal in self.reveals.values_mut() {
                reveal.settle(Instant::now());
            }
        }
        self.rebuild(0, cx);
        cx.notify();
    }
    /// Stop visible work immediately, while the provider drains and saves.
    pub(crate) fn stop_streaming(&mut self, cx: &mut Context<Self>) {
        let start = self
            .source
            .iter()
            .rposition(Row::is_prompt)
            .map_or(0, |at| at + 1);
        for ix in start..self.source.len() {
            let running = self
                .facts
                .get(ix)
                .and_then(|facts| facts.as_deref())
                .filter(|facts| facts.call.state == ToolState::Running);
            let Some(facts) = running else {
                continue;
            };
            let mut tool = (*facts.call).clone();
            tool.state = ToolState::Cancelled;
            if tool.output.is_empty() {
                tool.output = "Cancelled".into();
            }
            let previous_bytes = self.source[ix].text.len();
            let text =
                serde_json::to_string(&tool).unwrap_or_else(|_| self.source[ix].text.clone());
            self.source[ix].text = text;
            self.source_bytes = self
                .source_bytes
                .saturating_sub(previous_bytes)
                .saturating_add(self.source[ix].text.len());
            self.facts[ix] = ToolFacts::parse(&self.source[ix].text).map(Arc::new);
        }
        self.invalidate_analysis();
        let now = Instant::now();
        for reveal in self.reveals.values_mut() {
            reveal.settle(now);
        }
        self.streaming(false, cx);
        self.rebuild(start, cx);
        cx.notify();
    }

    pub(crate) fn streaming(&mut self, streaming: bool, cx: &mut Context<Self>) {
        if self.streaming == streaming {
            return;
        }
        // What the user already reads while the Bot works, such as its
        // opening sentence, must not enter again when the run settles.
        let shown: HashSet<usize> = if self.bot && !streaming {
            let run = self
                .source
                .iter()
                .rposition(|r| r.is_prompt())
                .map_or(0, |i| i + 1);
            (run..self.source.len())
                .filter(|&at| self.source[at].first && !self.bot_prose_hidden(at))
                .collect()
        } else {
            HashSet::new()
        };
        self.streaming = streaming;
        self.invalidate_analysis();
        if streaming {
            self.active_provider_turn_id = None;
            self.live_start = self.source.len();
            // The provider starts before its prompt arrives. Keep an ordinary
            // chat's existing spacer and scroll position until patch accepts
            // that prompt, just as React pins on lastUserId rather than busy.
            // Otherwise the old spacer collapses for a frame before the new
            // prompt gets its own anchor and entrance.
            if self.bot {
                self.show_jump = false;
                self.list.set_follow_mode(FollowMode::Tail);
            }
            self.started = Some(std::time::Instant::now());
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(1))
                        .await;
                    let keep = this
                        .update(cx, |this, cx| {
                            // The working time redraws the whole transcript;
                            // skip it while the tab or the app is out of view.
                            if this.streaming && this.visible && crate::pulse::app_active(cx) {
                                cx.notify_paint();
                            }
                            this.streaming
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                }
            })
            .detach();
        } else {
            self.follow.until = Some(Instant::now() + std::time::Duration::from_millis(1200));
            if let Some(started) = self.started.take()
                && let Some(turn) = self.active_turn()
            {
                self.elapsed.insert(turn, started.elapsed());
                let completed_at = native_code_core::time::now_ms();
                let started_at =
                    Some(completed_at.saturating_sub(started.elapsed().as_millis() as u64));
                let info = self.turns.entry(turn).or_default();
                info.provider = self.provider.clone();
                info.model = self.model.clone();
                info.started_at = started_at;
                info.duration_ms = started.elapsed().as_millis() as u64;
                info.duration_known = true;
                info.completed_at = started_at.and_then(|at| at.checked_add(info.duration_ms));
            }
        }
        if !streaming && self.bot && self.visible && !cx.reduce_motion() {
            // The reply a Bot kept in its trail while it worked appears now.
            let now = Instant::now();
            let run = self
                .source
                .iter()
                .rposition(|r| r.is_prompt())
                .map_or(0, |i| i + 1);
            for at in run..self.source.len() {
                let row = &self.source[at];
                if row.first
                    && row.role == "assistant"
                    && !shown.contains(&at)
                    && !row.text.trim_start().starts_with("<reaction>")
                {
                    self.entrances.insert(at, now);
                }
            }
        }
        // Starting a normal turn must not re-open the previous turn's work or
        // rebuild it as live while the new prompt is still in transit.
        if (!streaming || self.bot) && !self.messages.is_empty() {
            let start = self
                .source
                .iter()
                .rposition(|r| r.is_prompt())
                .map_or(0, |i| i + 1);
            self.rebuild(start, cx);
        } else {
            cx.notify();
        }
    }
    pub(crate) fn is_visible(&self) -> bool {
        self.visible
    }
    pub(crate) fn visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.selection.clear();
        let now = Instant::now();
        // Settled tabs retain their parsed rows, measured heights and scroll
        // anchor. Only undisplayed text or outgoing animation rows need a
        // source rebuild when visibility changes.
        let rebuild_from = self
            .reveals
            .iter()
            .filter(|(_, reveal)| reveal.behind())
            .map(|(&at, _)| at)
            .chain(
                self.motions
                    .iter()
                    .filter(|(_, motion)| !motion.opening)
                    .map(|(key, _)| key.0),
            )
            .min();
        let panels: HashSet<_> = self.agent_panels.animate().into_iter().collect();
        if !self.motions.is_empty() || !panels.is_empty() {
            self.phase_layouts.clear();
            for (ix, row) in self.rows.iter().enumerate() {
                if self.motions.contains_key(&row.key) || panels.contains(&row.key.0) {
                    self.list.remeasure_items(ix..ix + 1);
                }
            }
        }
        self.prompt_rise = None;
        self.prompt_rise_pending = false;
        self.burst = None;
        self.entrances.clear();
        self.follow = Follow::default();
        for reveal in self.reveals.values_mut() {
            reveal.settle(now);
        }
        self.visible = false;
        for state in self
            .delegation_motions
            .values_mut()
            .chain(self.launch_motions.values_mut())
            .chain(self.job_motions.values_mut())
        {
            state.born = now
                .checked_sub(std::time::Duration::from_secs(1))
                .unwrap_or(now);
            state.status_born = None;
        }
        for scroll in self.phase_scrolls.values_mut() {
            scroll.enable(false);
        }
        self.motions.clear();
        self.agent_panels.settle();
        if let Some(start) = rebuild_from.filter(|_| !self.source.is_empty()) {
            self.rebuild(start.min(self.source.len() - 1), cx);
        }
        self.visible = visible;
        if visible {
            cx.notify();
        }
    }
    pub(crate) fn identity(&mut self, provider: &str, model: &str) {
        self.provider = provider.into();
        self.model = model.into();
        if self.streaming
            && let Some(turn) = self.active_turn()
        {
            let info = self.turns.entry(turn).or_default();
            info.provider = provider.into();
            info.model = model.into();
        }
    }
    /// Final assistant prose of the latest turn, bounded for external replies
    /// such as Telegram, without the notification body clipping.
    pub(crate) fn final_reply_text(&self, limit: usize) -> String {
        let Some(end) = self
            .source
            .iter()
            .rposition(|row| row.role == "assistant" && !row.text.trim().is_empty())
        else {
            return String::new();
        };
        let mut start = end;
        while start > 0 && !self.source[start].first && self.source[start - 1].role == "assistant" {
            start -= 1;
        }
        let mut text = String::new();
        for row in &self.source[start..=end] {
            text.push_str(&row.text);
            if text.len() > limit.saturating_mul(4) {
                break;
            }
        }
        native_code_core::response::limit(text.trim(), limit)
    }

    /// Latest assistant message, including its virtualized continuation rows.
    pub(crate) fn notification_reply_body(&self) -> String {
        let Some(end) = self
            .source
            .iter()
            .rposition(|row| row.role == "assistant" && !row.text.trim().is_empty())
        else {
            return String::new();
        };
        let mut start = end;
        while start > 0 && !self.source[start].first && self.source[start - 1].role == "assistant" {
            start -= 1;
        }
        let mut text = String::new();
        for row in &self.source[start..=end] {
            text.push_str(&row.text);
            // A notification needs only the first paragraph and 240 code units.
            // Retain enough extra text to distinguish a 240-unit body from one
            // requiring the ellipsis, without cloning a giant reply.
            if text.encode_utf16().count() > 480 {
                break;
            }
        }
        crate::notifications::delivery::clip_body(&text)
    }

    /// Tauri's appendUser: paint the prompt and working receipt in the send
    /// handler. The worker replaces these same rows after saving them. Build
    /// the attachment manifest without touching the filesystem on the UI thread.
    pub(crate) fn submit_prompt(
        &mut self,
        prompt: &str,
        settings: &native_code_core::agent::Settings,
        cx: &mut Context<Self>,
    ) {
        let mut submitted = native_code_core::transcript::Transcript::default();
        submitted.begin(if settings.internal_message {
            "bot-system"
        } else {
            "user"
        });
        submitted.rows[0].sent_at = settings
            .bot_sent_at
            .or_else(|| {
                settings
                    .turn_model
                    .as_ref()
                    .and_then(|turn| turn.started_at)
            })
            .or(submitted.rows[0].sent_at);
        submitted.append(prompt);
        if !settings.attachments.is_empty() {
            submitted.rows.push(Row {
                role: native_code_core::transcript::attachments::ROLE.into(),
                text: native_code_core::transcript::attachments::from_paths(&settings.attachments)
                    .to_string(),
                first: true,
                sent_at: None,
            });
        }
        submitted.begin("assistant");
        if !settings.internal_message && !self.bot && self.visible && !cx.reduce_motion() {
            self.burst = burst::Kind::from_prompt(prompt, settings)
                .map(|kind| burst::Burst::new(self.source.len(), kind));
        }
        if self.bot {
            self.submitted_bot_message = settings.bot_message_id.clone();
        }
        self.patch_view(self.source.len(), submitted.rows, cx);
    }

    /// Patch the store's window from `start`, a row of `source_rows`.
    pub(crate) fn patch(&mut self, start: usize, rows: Vec<Row>, cx: &mut Context<Self>) {
        self.patch_view(self.base + start, rows, cx);
    }
    fn patch_view(&mut self, start: usize, rows: Vec<Row>, cx: &mut Context<Self>) {
        self.patch_view_inner(start, rows, None, cx);
    }
    /// Like [`Self::patch_view`], with tool facts already computed on a worker.
    pub(super) fn patch_view_with_facts(
        &mut self,
        start: usize,
        rows: Vec<Row>,
        facts: Vec<Option<Arc<ToolFacts>>>,
        cx: &mut Context<Self>,
    ) {
        self.patch_view_inner(start, rows, Some(facts), cx);
    }
    /// Recomputes cached tool facts for tool messages starting at `start_at`
    /// whose first row is before `through`.
    pub(super) fn refresh_facts(&mut self, start_at: usize, through: usize) {
        let len = self.source.len();
        self.facts.resize(len, None);
        if len == 0 {
            return;
        }
        let mut at = start_at.min(len - 1);
        while at < len && at < through.max(start_at + 1) {
            let mut end = at + 1;
            while end < len && !self.source[end].first {
                end += 1;
            }
            for slot in &mut self.facts[at..end] {
                *slot = None;
            }
            if self.source[at].role == "tool" {
                let parsed = if end == at + 1 {
                    ToolFacts::parse(&self.source[at].text)
                } else {
                    let text: String = self.source[at..end]
                        .iter()
                        .map(|row| row.text.as_str())
                        .collect();
                    ToolFacts::parse(&text)
                };
                self.facts[at] = parsed.map(Arc::new);
            }
            at = end;
        }
    }
    /// Drops the cached phase scan and turn aggregates after source or facts
    /// changed outside `patch_view_inner`.
    pub(super) fn invalidate_analysis(&mut self) {
        self.activity = None;
        self.turn_cache.clear();
    }
    fn ensure_activity(&mut self) -> Arc<phases::Activity> {
        if let Some(activity) = &self.activity {
            return activity.clone();
        }
        let activity = Arc::new(phases::Activity::build(
            &self.source,
            &self.facts,
            self.streaming,
        ));
        self.activity = Some(activity.clone());
        activity
    }
    /// Updates the cached phase scan for a patch. Returns `true` when the
    /// patch only touched the last message and was processed incrementally.
    fn sync_activity(&mut self, first_changed: usize, old_len: usize) -> bool {
        if let Some(mut activity) = self.activity.take()
            && let Some(inner) = Arc::get_mut(&mut activity)
            && inner.sync(
                &self.source,
                &self.facts,
                self.streaming,
                first_changed,
                old_len,
            )
        {
            self.activity = Some(activity);
            return true;
        }
        self.activity = Some(Arc::new(phases::Activity::build(
            &self.source,
            &self.facts,
            self.streaming,
        )));
        false
    }
    fn extend_turn_cache(
        source: &[Row],
        facts: &[Option<Arc<ToolFacts>>],
        entry: &mut TurnCache,
        from: usize,
        end: usize,
    ) {
        let mut at = from.min(end);
        while at < end {
            let role = source[at].role.as_str();
            match role {
                "assistant" => entry.assistant_rows.push(at),
                "tool" => {
                    entry.work_rows.push(at);
                    if let Some(facts) = facts.get(at).and_then(|facts| facts.as_deref()) {
                        if facts.is_failed_plain() {
                            entry.failed_plain_rows.push(at);
                        }
                        if facts.panel.is_none() && facts.connector.is_some() {
                            entry.connector_rows.push(at);
                        }
                        for &(started, id) in &facts.launches {
                            entry
                                .launch_candidates
                                .push((at, if started { 1 } else { 2 }, id));
                        }
                    }
                }
                "interjection" => {
                    if phases::job_at(source, at).is_some() {
                        entry.work_rows.push(at);
                    }
                }
                "bot-launch" => {
                    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&source[at].text)
                        && let Some(id) = value["sessionId"].as_i64().or_else(|| {
                            native_code_core::bot::work::session_handle(&value["sessionId"])
                        })
                    {
                        entry.launch_candidates.push((at, 0, id));
                    }
                }
                _ => {}
            }
            let mut next = at + 1;
            while next < end && !source[next].first {
                next += 1;
            }
            at = next;
        }
    }
    fn build_turn_cache(&self, turn: usize) -> TurnCache {
        let len = self.source.len();
        let end = (turn.min(len)..len)
            .find(|&i| self.source[i].is_prompt())
            .unwrap_or(len);
        let mut entry = TurnCache {
            end,
            version: 1,
            ..Default::default()
        };
        Self::extend_turn_cache(&self.source, &self.facts, &mut entry, turn, end);
        entry
    }
    fn last_turn_key(&self) -> Option<usize> {
        let prompt = self.source.iter().rposition(Row::is_prompt)?;
        Some(
            (prompt..self.source.len())
                .find(|&i| !self.source[i].is_prompt())
                .unwrap_or(self.source.len()),
        )
    }
    /// Refreshes the cached aggregates of the last turn after a tail patch.
    fn patch_turn_cache(&mut self, affected_from: usize, text_only_assistant: bool) {
        if self.turn_cache.is_empty() {
            return;
        }
        let len = self.source.len();
        let last_turn = match self.last_turn_key() {
            Some(turn) => turn,
            None => 0,
        };
        if affected_from < last_turn || !self.turn_cache.contains_key(&last_turn) {
            if affected_from >= last_turn && !self.turn_cache.contains_key(&last_turn) {
                return;
            }
            self.turn_cache.clear();
            return;
        }
        let entry = self.turn_cache.get_mut(&last_turn).unwrap();
        let cut = |rows: &mut Vec<usize>| {
            let keep = rows.partition_point(|&row| row < affected_from);
            rows.truncate(keep);
        };
        cut(&mut entry.assistant_rows);
        cut(&mut entry.work_rows);
        cut(&mut entry.failed_plain_rows);
        cut(&mut entry.connector_rows);
        let keep = entry
            .launch_candidates
            .partition_point(|&(row, _, _)| row < affected_from);
        entry.launch_candidates.truncate(keep);
        entry.end = len;
        Self::extend_turn_cache(&self.source, &self.facts, entry, affected_from, len);
        if !text_only_assistant {
            entry.version = entry.version.wrapping_add(1);
        }
    }
    /// Snapshot of a turn's derived aggregates. Reuses cached runs and git
    /// card when only streaming text changed.
    fn turn_snapshot(&mut self, turn: usize, activity: &phases::Activity) -> TurnSnapshot {
        let mut entry = match self.turn_cache.remove(&turn) {
            Some(entry) => entry,
            None => self.build_turn_cache(turn),
        };
        let end = entry.end;
        let last_assistant = entry.assistant_rows.last().copied();
        let awaiting_answer = last_assistant.filter(|&at| !self.answer_visible(at));
        let final_answer = entry
            .assistant_rows
            .iter()
            .rev()
            .copied()
            .find(|&at| self.answer_visible(at));
        let has_work = !self.bot
            && final_answer
                .is_some_and(|answer| entry.work_rows.first().is_some_and(|&work| work < answer));
        let ready = final_answer.is_some_and(|answer| self.answer_visible(answer));
        let fold_target = final_answer.filter(|_| has_work && ready);
        self.fold_targets.insert(turn, fold_target);
        let fold_closed = self.fold_work
            && has_work
            && ready
            && !self.work_folds.get(&turn).copied().unwrap_or(false);
        let turn_runs_apply = self.bot || fold_closed;
        let needs_runs = if self.bot && !self.show_activity {
            false
        } else {
            self.bot || fold_closed
        };
        let runs = if needs_runs {
            if entry.runs_version != entry.version || entry.runs.is_none() {
                let runs: Vec<phases::ConnectorRun> = if entry.connector_rows.is_empty() {
                    Vec::new()
                } else {
                    activity
                        .phases()
                        .runs
                        .iter()
                        .filter(|run| run.start >= turn && run.start < end)
                        .cloned()
                        .collect()
                };
                entry.runs = Some(Arc::new(phases::ShownRuns::new(phases::runs_by_app(runs))));
                entry.runs_version = entry.version;
            }
            entry.runs.clone().unwrap_or_default()
        } else {
            Arc::new(phases::ShownRuns::default())
        };
        let failed_work = if fold_closed {
            let before = final_answer.unwrap_or(end);
            entry.failed_plain_rows.partition_point(|&at| at < before)
        } else {
            0
        };
        let git_key = (entry.version, self.streaming, final_answer);
        if entry.git_key != Some(git_key) {
            entry.git_card = self.git_card(turn, end, final_answer);
            entry.git_key = Some(git_key);
        }
        let git_card = entry.git_card.clone();
        let mut launches = Vec::new();
        for &(_, kind, id) in &entry.launch_candidates {
            let include = match kind {
                0 | 1 => true,
                _ => self.launches.contains_key(&id),
            };
            if include && !launches.contains(&id) {
                launches.push(id);
            }
        }
        self.turn_cache.insert(turn, entry);
        TurnSnapshot {
            end,
            awaiting_answer,
            final_answer,
            has_work,
            ready,
            git_card,
            turn_runs_apply,
            runs,
            failed_work,
            launches,
        }
    }
    fn patch_view_inner(
        &mut self,
        start: usize,
        rows: Vec<Row>,
        precomputed: Option<Vec<Option<Arc<ToolFacts>>>>,
        cx: &mut Context<Self>,
    ) {
        if rows.is_empty() {
            return;
        }
        crate::hang_watchdog::mark_ui_op("transcript:patch");
        if start > self.source.len() {
            // A stale or parallel turn can publish rows past the window this
            // view received (a skipped update, another writer, a replaced
            // history). Never panic over a view that fell behind storage:
            // Conversation::resync_history reloads the window from the store.
            log::warn!(
                target: "native_code_gpui::transcript",
                "Dropped non-contiguous transcript patch at row {start} with {} known rows",
                self.source.len()
            );
            return;
        }
        let known = self.source.len();
        let rows_len = rows.len();
        let old_msg_start = if start < known {
            let mut ix = start;
            while ix > 0 && !self.source[ix].first {
                ix -= 1;
            }
            Some(ix)
        } else {
            None
        };
        let old_role = old_msg_start.map(|ix| self.source[ix].role.clone());
        let old_has_visual =
            start < known && self.source[start..].iter().any(|row| row.role == "visual");
        let new_has_visual = rows.iter().any(|row| row.role == "visual");
        let visuals_touched = start == 0 || old_has_visual || new_has_visual;
        let previous_latest = if visuals_touched {
            self.latest_visuals.clone()
        } else {
            HashMap::new()
        };
        for (ix, row) in rows.into_iter().enumerate() {
            let ix = start + ix;
            let bytes = row.text.capacity().saturating_add(row.role.capacity());
            if ix < self.source.len() {
                let old = &self.source[ix];
                self.source_bytes = self
                    .source_bytes
                    .saturating_sub(old.text.capacity().saturating_add(old.role.capacity()));
                self.source[ix] = row;
            } else {
                self.source.push(row);
            }
            self.source_bytes = self.source_bytes.saturating_add(bytes);
        }
        match precomputed {
            Some(facts) => {
                self.facts.resize(self.source.len(), None);
                let from = start.min(self.facts.len());
                let to = (start + facts.len()).min(self.facts.len());
                if from < to {
                    self.facts[from..to].clone_from_slice(&facts[..to - from]);
                }
            }
            None => {
                if self.source.is_empty() {
                    self.facts.clear();
                } else {
                    let mut enclosing = start.min(self.source.len() - 1);
                    while enclosing > 0 && !self.source[enclosing].first {
                        enclosing -= 1;
                    }
                    self.refresh_facts(enclosing, start + rows_len);
                }
            }
        }
        let new_msg_start = {
            let mut ix = start.min(self.source.len().saturating_sub(1));
            while ix > 0 && !self.source[ix].first {
                ix -= 1;
            }
            ix
        };
        let affected_from = old_msg_start.map_or(new_msg_start, |old| old.min(new_msg_start));
        let text_only_assistant =
            old_msg_start == Some(affected_from) && old_role.as_deref() == Some("assistant") && {
                let mut at = affected_from;
                let mut all = true;
                while at < self.source.len() {
                    if self.source[at].role != "assistant" {
                        all = false;
                        break;
                    }
                    let mut next = at + 1;
                    while next < self.source.len() && !self.source[next].first {
                        next += 1;
                    }
                    at = next;
                }
                all
            };
        let tail_ok = self.sync_activity(start, known);
        self.patch_turn_cache(affected_from, text_only_assistant);
        // New publications (updates or tombstones) change which row of an id
        // renders: refresh the caches and rebuild from the earliest row that
        // showed the previous publication or placed it in prose.
        let mut affected: Vec<String> = Vec::new();
        if new_has_visual || old_has_visual {
            let mut scan = start;
            while scan < self.source.len() {
                let mut end = scan + 1;
                while end < self.source.len() && !self.source[end].first {
                    end += 1;
                }
                if self.source[scan].role == "visual" {
                    let text: String = self.source[scan..end]
                        .iter()
                        .map(|row| row.text.as_str())
                        .collect();
                    if let Ok(document) =
                        serde_json::from_str::<native_code_core::visual::VisualDocument>(&text)
                    {
                        self.published.remove(&document.id);
                        if document.removed || previous_latest.contains_key(&document.id) {
                            self.visual_state.remove(&document.id);
                        }
                        if !affected.contains(&document.id) {
                            affected.push(document.id);
                        }
                    }
                }
                scan = end;
            }
        }
        let mut affected_start = None;
        if !affected.is_empty() {
            for block in 0..self.source.len() {
                if !self.source[block].first {
                    continue;
                }
                let mut block_end = block + 1;
                while block_end < self.source.len() && !self.source[block_end].first {
                    block_end += 1;
                }
                let block_text: String = self.source[block..block_end]
                    .iter()
                    .map(|row| row.text.as_str())
                    .collect();
                let shown = self.source[block].role == "visual"
                    && serde_json::from_str::<native_code_core::visual::VisualDocument>(
                        &block_text,
                    )
                    .is_ok_and(|document| affected.contains(&document.id));
                let placed_in = self.source[block].role == "assistant"
                    && affected
                        .iter()
                        .any(|id| block_text.contains(&format!("](visual:{id})")));
                if shown || placed_in {
                    affected_start =
                        Some(affected_start.map_or(block, |earliest: usize| earliest.min(block)));
                }
            }
        }
        if visuals_touched {
            self.latest_visuals = visuals::latest_publications(&self.source);
        }
        self.visuals.retain(|&start, _| {
            self.source
                .get(start)
                .is_some_and(|row| row.role == "visual")
        });
        self.artifact_cards.retain(|&start, _| {
            self.source
                .get(start)
                .is_some_and(|row| row.role == native_code_core::artifacts::ROLE)
        });
        self.image_cards.retain(|&start, _| {
            self.facts
                .get(start)
                .and_then(|facts| facts.as_deref())
                .is_some_and(ToolFacts::is_image_card)
        });
        self.web_cards.retain(|&start, _| {
            self.facts
                .get(start)
                .and_then(|facts| facts.as_deref())
                .is_some_and(ToolFacts::is_web_card)
        });
        if start == 0 {
            self.placed.clear();
        }
        self.published.retain(|_, (at, _)| *at < start);
        let placed = self.placed.len();
        for row in &self.source[start..] {
            if row.role == "assistant" {
                visuals::placements(&row.text, &mut self.placed);
            }
        }
        let placed = self.placed.len() != placed;
        if known == 0 && self.bot && !self.streaming {
            self.history_start = history::page_start(&self.source, self.source.len());
        }
        if self.bot {
            let affected = self.source[..start.min(self.source.len())]
                .iter()
                .rposition(|row| row.first && row.is_prompt())
                .unwrap_or(0);
            self.bot_groups.get_mut().retain(|&turn, _| turn < affected);
        }
        if self.streaming
            && let Some(id) = self.active_provider_turn_id.clone()
            && let Some(turn) = self.active_turn()
        {
            self.turns.entry(turn).or_default().provider_turn_id = Some(id);
        }
        if self.streaming
            && let Some(turn) = self.active_turn()
        {
            let provider = self.provider.clone();
            let model = self.model.clone();
            self.turns
                .entry(turn)
                .or_insert_with(|| native_code_core::agent::TurnInfo {
                    provider,
                    model,
                    ..Default::default()
                });
        }
        if self.streaming {
            for prompt in known..self.source.len() {
                if self.source[prompt].first && self.source[prompt].is_prompt() {
                    let turn = (prompt + 1..self.source.len())
                        .find(|&at| self.source[at].first)
                        .unwrap_or(self.source.len());
                    let provider = self.provider.clone();
                    let model = self.model.clone();
                    let provider_turn_id = self.active_provider_turn_id.clone();
                    let joined_turn = self
                        .active_turn()
                        .filter(|&root| root < turn && self.source[prompt].role == "user");
                    self.turns
                        .entry(turn)
                        .or_insert_with(|| native_code_core::agent::TurnInfo {
                            provider,
                            model,
                            provider_turn_id,
                            joined_turn,
                            ..Default::default()
                        });
                }
            }
        }
        // A fresh prompt takes the top anchor, so its reply opens under it.
        // An accepted steer joins the running provider turn instead: it reads
        // below what was already said there and never replaces that anchor.
        // Replayed snapshots must not move the anchor or resume following.
        let steer = (known..self.source.len())
            .rfind(|&ix| self.source[ix].first && self.source[ix].is_prompt())
            .filter(|&prompt| {
                let turn = (prompt + 1..self.source.len())
                    .find(|&at| self.source[at].first)
                    .unwrap_or(self.source.len());
                self.turns
                    .get(&turn)
                    .and_then(|info| info.joined_turn)
                    .is_some_and(|root| root < turn)
            });
        if self.streaming
            && !self.bot
            && let Some(prompt) = (known..self.source.len())
                .rfind(|&ix| self.source[ix].first && self.source[ix].is_prompt())
        {
            if steer != Some(prompt) {
                self.anchor_turn = self.anchor_prompts.then_some(prompt);
            }
            // React's ordinary transcript introduces a sent prompt itself.
            // Start a fresh follow baseline instead of adding a second glide.
            self.follow = Follow::default();
            self.show_jump = false;
            self.list.set_follow_mode(FollowMode::Tail);
        }
        if let Some(prompt) = self.anchor_turn
            && self.source.get(prompt).is_some_and(|r| r.is_prompt())
            && self.introduced_prompt != Some(prompt)
            && self.streaming
            && start <= prompt
        {
            self.introduced_prompt = Some(prompt);
            if self.visible && !cx.reduce_motion() {
                self.prompt_rise = Some((prompt, Instant::now()));
                self.prompt_rise_pending = true;
            }
        }
        // Messages that arrive while the chat is open slide and fade in;
        // history that loads or replays does not.
        if self.bot && self.streaming && self.visible && !cx.reduce_motion() {
            let now = Instant::now();
            for ix in start.max(known)..self.source.len() {
                let row = &self.source[ix];
                if row.first && progress::is_note(row) {
                    self.entrances.insert(ix, now);
                }
                if !row.first || !matches!(row.role.as_str(), "user" | "assistant") {
                    continue;
                }
                let queued = if row.role == "user" {
                    // A long prompt spans storage rows. Match its full text so
                    // wrapping and newline chunking don't create another entrance.
                    let end = (ix + 1..self.source.len())
                        .find(|&at| self.source[at].first)
                        .unwrap_or(self.source.len());
                    let text: String = self.source[ix..end]
                        .iter()
                        .map(|r| r.text.as_str())
                        .collect();
                    self.pending
                        .iter()
                        .find(|message| text.starts_with(message.text.as_ref()))
                        .map(|message| self.pending_entrances.get(&message.id).copied())
                        .or_else(|| {
                            self.taken
                                .iter()
                                .rev()
                                .find(|message| {
                                    now.duration_since(message.removed_at).as_secs_f32() < 2.
                                        && text.starts_with(message.text.as_ref())
                                })
                                .map(|message| message.entrance)
                        })
                } else {
                    None
                };
                // Delivery keeps the same animation clock as the optimistic
                // bubble. A settled bubble stays settled; an in-flight slide
                // continues even when clearing a multiline composer resizes us.
                let entrance = queued.map_or(Some(now), |born| {
                    born.filter(|born| now.duration_since(*born).as_secs_f32() < 0.36)
                });
                if let Some(born) = entrance {
                    self.entrances.insert(ix, born);
                }
            }
        }
        self.outline.patched(&self.source, start);
        // A newly placed visual leaves its own row earlier in the turn, so the
        // whole turn rebuilds rather than just the changed suffix.
        let expanded = placed || affected_start.is_some();
        let start = if placed {
            self.source[..start]
                .iter()
                .rposition(|r| r.is_prompt())
                .map_or(0, |i| i + 1)
        } else {
            start
        };
        let start = affected_start.map_or(start, |earlier| start.min(earlier));
        let tail_ok = tail_ok && !expanded;
        if tail_ok {
            self.rebuild_rows_inner(start, true, cx);
            cx.notify();
        } else {
            self.rebuild(start, cx);
        }
    }
    fn rebuild(&mut self, start: usize, cx: &mut Context<Self>) {
        self.rebuild_rows(start, cx);
        cx.notify();
    }
    /// `rebuild` for a caller that notifies itself.
    fn rebuild_rows(&mut self, start: usize, cx: &mut Context<Self>) {
        self.rebuild_rows_inner(start, false, cx);
    }
    fn rebuild_rows_inner(&mut self, start: usize, tail_ok: bool, cx: &mut Context<Self>) {
        crate::hang_watchdog::mark_ui_op("transcript:rebuild");
        self.sync_activity_panels(cx);
        #[cfg(test)]
        {
            self.rebuild_passes += 1;
        }
        // A live step card outside the rebuilt suffix would outlive its turn.
        let start = self
            .live_card
            .map_or(start, |turn| start.min(self.prompt_start(turn)));
        self.phase_layouts.clear();
        let now = Instant::now();
        let following = self.list.is_following_tail();
        let offset = self.list.logical_scroll_top();
        let anchor = self.rows.get(offset.item_ix).map(|r| r.key);
        let anchor_turn = self
            .rows
            .get(offset.item_ix)
            .and_then(|r| self.messages.get(r.message))
            .map(|m| m.turn);
        let current_turn = self.source[..(start + 1).min(self.source.len())]
            .iter()
            .rposition(|r| r.is_prompt())
            .map_or(0, |i| i + 1);
        let current_end = (current_turn..self.source.len())
            .find(|&i| self.source[i].is_prompt())
            .unwrap_or(self.source.len());
        // Advance incoming prose before choosing the displayed block. Its
        // first visible words and the previous block's replacement must be
        // committed together, including after an empty provider placeholder.
        if !self.bot
            && let Some(at) = (current_turn..current_end)
                .rev()
                .find(|&i| self.source[i].role == "assistant" && self.source[i].first)
        {
            let end = (at + 1..current_end)
                .find(|&i| self.source[i].first)
                .unwrap_or(current_end);
            let text: String = self.source[at..end]
                .iter()
                .map(|r| r.text.as_str())
                .collect();
            self.prepare_reveal(at, end, &text, true, now, cx.reduce_motion());
        }
        let candidate = (current_turn..current_end).rev().find(|&i| {
            self.source[i].role == "assistant" && self.source[i].first && self.answer_visible(i)
        });
        let target =
            candidate.filter(|&answer| phases::any_work(&self.source[current_turn..answer]));
        let layout_changed = self.fold_targets.get(&current_turn).copied().flatten() != target;
        // A tail update rebuilds the previous source message too (to drop its
        // transient actions/activity rows), so web/image cards there also force
        // a full rebuild.
        let scan_from = self
            .messages
            .last()
            .map_or(start, |message| message.start.min(start));
        #[cfg(debug_assertions)]
        let force_full = self.bot && perf_bot_full();
        #[cfg(not(debug_assertions))]
        let force_full = false;
        let tail_ok = tail_ok
            && !force_full
            && !self.document
            && !layout_changed
            // Bot prose and manifests can reorder follow-ups or refresh a
            // prompt's attachments; only hidden tool rows take the tail path.
            && (!self.bot
                || self
                    .source
                    .get(start)
                    .is_some_and(|row| row.role == "tool"))
            && self
                .facts
                .get(scan_from.min(self.facts.len())..)
                .is_none_or(|facts| {
                    facts
                        .iter()
                        .flatten()
                        .all(|facts| facts.web_step.is_none() && facts.image_step.is_none())
                });
        #[cfg(test)]
        if tail_ok {
            self.tail_rebuilds += 1;
        }
        let activity_arc = self.ensure_activity();
        let activity = activity_arc.phases();
        let live_runs = activity_arc.shown_runs();
        let known_message = self.messages.iter().any(|m| {
            m.start <= start
                && m.role == "assistant"
                && self
                    .source
                    .get(start)
                    .is_some_and(|r| r.role == "assistant")
        });
        let appending_new_message = tail_ok
            && self.source.get(start).is_some_and(|r| r.first)
            && self.messages.last().is_none_or(|m| m.start < start);
        let previous_tail = appending_new_message && !self.messages.is_empty();
        let mut message_ix = if appending_new_message {
            if previous_tail {
                self.messages.len() - 1
            } else {
                self.messages.len()
            }
        } else {
            self.messages
                .partition_point(|m| m.start <= start)
                .saturating_sub(1)
        };
        if !tail_ok {
            while message_ix > 0
                && matches!(
                    self.messages[message_ix].role.as_str(),
                    "tool" | "reasoning" | "interjection"
                )
                && matches!(
                    self.messages[message_ix - 1].role.as_str(),
                    "tool" | "reasoning" | "interjection"
                )
            {
                message_ix -= 1;
            }
            if (layout_changed
                || !known_message
                || self.source.get(start).is_none_or(|r| r.role != "assistant"))
                && {
                    let start = start.min(self.source.len());
                    let from = self.source[..start]
                        .iter()
                        .rposition(Row::is_prompt)
                        .map_or(0, |i| i + 1);
                    phases::any_work(&self.source[from..start])
                }
            {
                while message_ix > 0
                    && !matches!(
                        self.messages[message_ix - 1].role.as_str(),
                        "user" | "bot-system"
                    )
                {
                    message_ix -= 1;
                }
            }
        }
        let current_turn_rows = {
            let first = self.messages.partition_point(|m| m.turn < current_turn);
            self.messages.get(first).map_or(self.rows.len(), |message| {
                message.display_start.min(self.rows.len())
            })
        };
        if !tail_ok
            && !self.bot
            && (self.facts[current_turn..current_end.min(self.facts.len())]
                .iter()
                .flatten()
                .any(|facts| facts.is_agent_panel())
                || self.rows[current_turn_rows..].iter().any(|row| {
                    self.messages
                        .get(row.message)
                        .is_some_and(|message| message.turn == current_turn)
                        && matches!(&row.body, Body::Tool { .. })
                        && self
                            .facts
                            .get(row.key.0)
                            .and_then(|facts| facts.as_deref())
                            .is_some_and(ToolFacts::is_agent_panel)
                }))
        {
            // Pinned runs sit below the fold's work rather than at their
            // original source offset. Rebuild the whole turn so a suffix
            // update cannot cut across that reordered stack. Include the old
            // rows: a patch can remove the run that caused the reordering.
            while message_ix > 0 && self.messages[message_ix - 1].start >= current_turn {
                message_ix -= 1;
            }
        }
        if self.bot && !tail_ok {
            // A run's prose hides behind later work, and a completion run
            // takes over the actions of the turn it continues, so rebuild from
            // the prompt that opens the whole group.
            let group = self.bot_group_start(current_turn);
            let prompt = self.prompt_start(group);
            while message_ix > 0
                && self
                    .messages
                    .get(message_ix)
                    .is_some_and(|m| m.start > prompt)
            {
                message_ix -= 1;
            }
        }
        let web_searches = if tail_ok {
            // `tail_ok` above already proved the rebuilt suffix has no web or
            // image cards, so its rows cannot join or draw a search group.
            WebSearchGroups::default()
        } else {
            self.web_search_groups(if message_ix == 0 {
                self.history_start
            } else {
                self.messages[message_ix].start
            })
        };
        let mut web_rewound = false;
        if !tail_ok && message_ix > 0 {
            // A new search can join a card drawn before the rebuilt suffix.
            let turn = self.source[..self.messages[message_ix].start]
                .iter()
                .rposition(Row::is_prompt)
                .map_or(0, |prompt| prompt + 1);
            if self.web_cards_stale(message_ix, turn, &web_searches) {
                while message_ix > 0 && self.messages[message_ix - 1].start >= turn {
                    message_ix -= 1;
                }
                web_rewound = true;
            }
        }
        let appending_new_message = appending_new_message && !web_rewound;
        let previous_tail = appending_new_message && !self.messages.is_empty();
        let source_start = if appending_new_message {
            if previous_tail {
                self.messages[message_ix].start
            } else {
                start
            }
        } else if message_ix == 0 {
            self.history_start
        } else {
            self.messages[message_ix].start
        };
        let display_start = if appending_new_message {
            if previous_tail {
                self.messages[message_ix].display_start
            } else {
                self.rows.len()
            }
        } else if message_ix == 0 {
            0
        } else {
            // A hidden opening message can inherit a pinned run's later
            // position. Cut before every displayed row in the source suffix,
            // including work that now appears above that run.
            self.messages[message_ix..]
                .iter()
                .map(|message| message.display_start)
                .min()
                .unwrap_or(self.rows.len())
        };
        let old_count = self.rows.len();
        let old_rows = self.rows[display_start..].to_vec();
        let old_layouts: Vec<_> = old_rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                (
                    row.clone(),
                    measurements::after_receipt(&self.rows, &self.messages, display_start + ix),
                )
            })
            .collect();
        let mut previous: HashMap<_, _> = self
            .messages
            .split_off(message_ix.min(self.messages.len()))
            .into_iter()
            .map(|m| (m.start, m))
            .collect();
        self.rows.truncate(display_start);
        // A thread keeps the card it got when it started; later work with it
        // updates that card instead of adding another one.
        let mut launched: HashSet<i64> = self
            .rows
            .iter()
            .filter_map(|row| match row.body {
                Body::Launch(id) => Some(id),
                _ => None,
            })
            .collect();
        let latest_visuals = self.latest_visuals.clone();
        let mut at = source_start;
        let mut turn = 0;
        let mut turn_end = 0;
        let mut final_answer = None;
        let mut awaiting_answer = None;
        let mut has_work = false;
        let mut ready = false;
        let mut git_card: Option<Arc<git_turns::GitCard>> = None;
        let mut git_live_shown = false;
        let mut turn_runs: Arc<phases::ShownRuns> = Arc::new(phases::ShownRuns::default());
        let mut turn_runs_apply = false;
        let mut failed_work = 0;
        let mut launches: Vec<i64> = Vec::new();
        let mut last_awaiting: Option<usize> = None;
        let mut touched_groups: Vec<usize> = Vec::new();
        while at < self.source.len() {
            let mut end = at + 1;
            while end < self.source.len() && !self.source[end].first {
                end += 1;
            }
            let role = self.source[at].role.clone();
            let is_prompt = self.source[at].is_prompt();
            let text: String = if role == "tool"
                && !self.bot
                && self.facts.get(at).is_some_and(|facts| facts.is_some())
            {
                // Tool rows render from cached facts; skip cloning their JSON.
                String::new()
            } else {
                self.source[at..end]
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect()
            };
            // Older native versions saved user cancellation as an error row.
            let stopped_notice = role == "error" && text.trim() == "Stopped";
            let (display_text, attachments) = if role == "user" {
                attachments::message(&self.source, end, &text)
            } else {
                (None, Arc::default())
            };
            let old = previous.remove(&at).filter(|p| p.role == role);
            let mut user_link = None;
            let (mut parser, mut markdown_blocks) = old
                .map(|p| (p.parser, p.markdown_blocks))
                .unwrap_or_else(|| {
                    (
                        self.prepared_parsers.remove(&at).unwrap_or_default(),
                        Vec::new(),
                    )
                });
            let message = self.messages.len();
            let first = self.rows.len();
            if at >= turn_end {
                turn = if is_prompt {
                    (at..self.source.len())
                        .find(|&i| !self.source[i].is_prompt())
                        .unwrap_or(self.source.len())
                } else {
                    self.source[..at]
                        .iter()
                        .rposition(|r| r.is_prompt())
                        .map_or(0, |i| i + 1)
                };
                let snap = self.turn_snapshot(turn, &activity_arc);
                turn_end = snap.end;
                awaiting_answer = snap.awaiting_answer;
                last_awaiting = snap.awaiting_answer;
                final_answer = snap.final_answer;
                has_work = snap.has_work;
                ready = snap.ready;
                git_card = snap.git_card;
                git_live_shown = false;
                turn_runs = snap.runs;
                turn_runs_apply = snap.turn_runs_apply;
                failed_work = snap.failed_work;
                launches = snap.launches;
            }
            if tail_ok
                && !is_prompt
                && activity.at(at).is_none()
                && let Some(group) = activity.group_ending_at(at)
                && group.start < source_start
            {
                touched_groups.push(group.start);
            }
            let runs = if turn_runs_apply {
                turn_runs.as_ref()
            } else {
                live_runs
            };
            let connector = runs.at(at).cloned();
            let in_run = runs.contains(at);
            let job = (role == "interjection")
                .then(|| phases::job_at(&self.source, at))
                .flatten();
            let parsed_tool: Option<Arc<ToolFacts>> = (role == "tool")
                .then(|| self.facts.get(at).and_then(Clone::clone))
                .flatten();
            let image_card_tool = parsed_tool
                .as_ref()
                .is_some_and(|facts| facts.is_image_card());
            let web_card_tool = parsed_tool
                .as_ref()
                .is_some_and(|facts| facts.is_web_card());
            // Image and web cards always stay visible inline, never folded.
            let card_tool = image_card_tool || web_card_tool;
            let folded = self.fold_work
                && !is_prompt
                && !card_tool
                && role != native_code_core::artifacts::ROLE
                && !activity.pinned.contains(&at)
                && (role != "interjection" || job.is_some())
                && has_work
                && ready
                && final_answer.is_some_and(|answer| at < answer)
                && !self
                    .work_folds
                    .get(&turn)
                    .copied()
                    .unwrap_or(!self.fold_work);
            if !self.document
                && !is_prompt
                && !stopped_notice
                && !matches!(
                    role.as_str(),
                    "bot-card"
                        | "remote-plan"
                        | "visual"
                        | native_code_core::artifacts::ROLE
                        | "bot-document"
                        | "bot-note"
                        | "bot-launch"
                        | native_code_core::transcript::attachments::ROLE
                )
                && !(self.bot && text.trim().starts_with("<reaction>"))
                && (at == 0
                    || self.source[..at]
                        .iter()
                        .rev()
                        .find(|row| {
                            row.role != native_code_core::transcript::attachments::ROLE
                                && !progress::is_note(row)
                        })
                        .is_some_and(Row::is_prompt)
                    // A run on a later day, such as a habit report, signs
                    // again under its own day.
                    || (self.bot && dates::opens_later_day(&self.source, at)))
                && !(self.bot
                    && self.bot_group_start(turn) != turn
                    && !(self.history_start > 0 && self.prompt_start(turn) == self.history_start))
            {
                self.rows.push(UiRow {
                    key: (0, 0),
                    body: Body::WorkLine {
                        turn,
                        // Unfolded work is always shown; the header only labels it.
                        expandable: has_work && ready && self.fold_work,
                        failed: failed_work,
                    },
                    message,
                    first: false,
                    last: false,
                    work: false,
                    work_tail: false,
                    thought_phase: None,
                });
            }
            let phase = activity.at(at);
            // A lone tool call gets the same header as a run of them ("Ran a
            // command"), opened to see the step. A milestone stays its own
            // line, and a lone thought is shown as it is.
            let grouped = phase.is_some_and(|group| {
                group.steps > 1 || (group.calls.len() == 1 && !group.calls[0].is_milestone())
            });
            let active = phase.is_some_and(|group| {
                self.streaming
                    && (group.end == self.source.len() || awaiting_answer == Some(group.end))
            });
            let phase_open = phase.is_none_or(|group| {
                !grouped
                    || self
                        .phases
                        .get(&group.start)
                        .copied()
                        .unwrap_or(self.phase_opens(active))
            });
            // A running pill turn shows one status line in place of its work
            // and prose; a settled one's card leads its reply.
            let git_stand_in = git_card.clone().filter(|card| {
                !is_prompt
                    && if card.live() {
                        matches!(role.as_str(), "tool" | "reasoning" | "assistant")
                    } else {
                        card.answer == Some(at)
                    }
            });
            if let Some(card) = &git_stand_in
                && !(card.live() && git_live_shown)
            {
                git_live_shown = true;
                self.rows.push(UiRow {
                    key: (0, 0),
                    body: Body::GitAction(card.clone()),
                    message,
                    first: false,
                    last: false,
                    work: false,
                    work_tail: false,
                    thought_phase: None,
                });
            }
            let git_hidden = git_stand_in.as_ref().is_some_and(|card| card.live());
            if !self.bot
                && !folded
                && !git_hidden
                && grouped
                && phase.is_some_and(|group| group.start == at)
            {
                let group = phase.unwrap();
                let (title, icon) = if group.calls.is_empty() {
                    (if active { "Thinking…" } else { "Thought" }.into(), "minus")
                } else {
                    group.summary(active)
                };
                let done = group
                    .calls
                    .iter()
                    .filter(|call| call.state != ToolState::Running)
                    .count();
                let failed = group
                    .calls
                    .iter()
                    .filter(|call| matches!(call.state, ToolState::Failed | ToolState::Cancelled))
                    .count();
                if tail_ok
                    && (active
                        || (self.phase_scrolls.contains_key(&group.start)
                            && !self
                                .phases
                                .get(&group.start)
                                .copied()
                                .unwrap_or(self.phase_opens(active))))
                {
                    self.windowed_phases.insert(group.start);
                }
                self.rows.push(UiRow {
                    key: (0, 0),
                    body: Body::Phase {
                        title,
                        group: group.start,
                        icon,
                        active,
                        steps: group.steps,
                        done,
                        failed,
                    },
                    message,
                    first: false,
                    last: false,
                    work: false,
                    work_tail: false,
                    thought_phase: None,
                });
            }
            let reaction = self.bot && role == "assistant" && text.trim().starts_with("<reaction>");
            if git_hidden && !card_tool {
                if role == "tool" {
                    self.seen_steps.insert(at);
                }
            } else if let Some(run) = connector {
                self.seen_steps.insert(at);
                self.rows.push(UiRow {
                    key: (0, 0),
                    body: Body::Connector(run),
                    message,
                    first: false,
                    last: false,
                    work: false,
                    work_tail: false,
                    thought_phase: None,
                });
            } else if in_run {
                // The run's row already speaks for this step.
                self.seen_steps.insert(at);
            } else if job.is_some() {
                // Every job keeps its own result card in the chat, in threads
                // and Bot chats alike; replaced progress reports fold away.
                if !activity.superseded.contains(&at)
                    && let Ok(note) = serde_json::from_str(&text)
                {
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::Job {
                            note,
                            origin: self.job_origin(at).map(Arc::new),
                        },
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            } else if role == "interjection" {
                if let Ok(note) =
                    serde_json::from_str::<native_code_core::transcript::Interjection>(&text)
                    && !note.is_hidden_marker()
                {
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::Interjection(note),
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            } else if role == "remote-plan" {
                if let Ok(plan) = serde_json::from_str(&text) {
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::RemotePlan(plan),
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            } else if role == native_code_core::artifacts::ROLE {
                if let Ok(reference) =
                    serde_json::from_str::<native_code_core::artifacts::ArtifactCardRef>(&text)
                    && let Some(reference) =
                        artifact_rows::resolve(&self.source, at, turn, turn_end, &reference)
                {
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::Artifact(Arc::new(reference)),
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            } else if role == "visual" {
                let document =
                    serde_json::from_str::<native_code_core::visual::VisualDocument>(&text)
                        .ok()
                        .filter(|document| document.validate().is_ok());
                // Only the effective (newest) publication of an id renders;
                // superseded rows and tombstones render nothing.
                let current = match &document {
                    Some(document) => {
                        !document.removed && latest_visuals.get(&document.id) == Some(&at)
                    }
                    None => true,
                };
                if current {
                    // An answer that places the visual draws it in its prose. While
                    // the turn runs, the call that published it stands for it, so
                    // it never appears above the answer and then jumps into it.
                    let elsewhere = document.as_ref().is_some_and(|document| {
                        self.placed.contains(&document.id)
                            || (self.streaming && at >= self.live_start)
                    });
                    if !elsewhere {
                        let body = match document {
                            Some(document) => Body::Visual(Arc::new(document)),
                            None => Body::Plain("This visual could not be loaded.".into()),
                        };
                        self.rows.push(UiRow {
                            key: (0, 0),
                            body,
                            message,
                            first: false,
                            last: false,
                            work: false,
                            work_tail: false,
                            thought_phase: None,
                        });
                    }
                }
            } else if self.bot && progress::is_note(&self.source[at]) {
                // The group's notes share the row of its first one.
                let group = self.bot_group_start(turn);
                if self
                    .progress_notes(group)
                    .first()
                    .is_some_and(|(first, _)| *first == at)
                {
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::Progress { turn: group },
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            } else if matches!(role.as_str(), "bot-card" | "bot-note") {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text)
                    && value["dismissed"] != true
                {
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::BotCard(value),
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            } else if stopped_notice
                || matches!(
                    role.as_str(),
                    "bot-document" | "bot-launch" | native_code_core::transcript::attachments::ROLE
                )
            {
                // Saved work references are rendered once under the settled reply.
            } else if reaction {
                // BotReactionBadge: the emoji sits on the message it answers.
                if let Some(emoji) = text
                    .trim()
                    .strip_prefix("<reaction>")
                    .and_then(|s| s.strip_suffix("</reaction>"))
                    .filter(|e| e.chars().count() <= 16)
                    && let Some(prompt) = self.source[..at].iter().rposition(|r| r.is_prompt())
                {
                    let prompt = self.source[..=prompt]
                        .iter()
                        .rposition(|r| r.first)
                        .unwrap_or(prompt);
                    let live = self.streaming && at >= self.live_start && self.visible;
                    match self.reactions.get(&prompt) {
                        Some((current, _)) if current == emoji => {}
                        _ => {
                            self.reactions
                                .insert(prompt, (emoji.into(), live.then_some(now)));
                        }
                    }
                }
            } else if self.bot
                && !card_tool
                && (matches!(role.as_str(), "tool" | "reasoning")
                    || (role == "assistant" && self.bot_prose_hidden(at)))
            {
                // groupBotTurnItems: the header carries the process, and the
                // prose said while working stays in the activity trail.
                if role == "tool" {
                    self.seen_steps.insert(at);
                }
            } else if (folded || activity.hidden.contains(&at) || !phase_open) && !card_tool {
                if role == "tool" {
                    self.seen_steps.insert(at);
                }
                // WorkFoldLine puts earlier commentary and work behind its receipt.
            } else if let Some(facts) = parsed_tool {
                if web_searches.absorbed(at) {
                    self.seen_steps.insert(at);
                } else {
                    let web_group = web_searches.cards.get(&at).cloned();
                    if tail_ok
                        && let Some(group) = phase.filter(|_| grouped)
                        && group.start < source_start
                    {
                        touched_groups.push(group.start);
                    }
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::Tool {
                            call: facts.call.clone(),
                            group: if card_tool {
                                None
                            } else {
                                phase.filter(|_| grouped).map(|group| group.start)
                            },
                            tail: phase.is_none_or(|group| group.last == at),
                            live: active,
                            web_group,
                        },
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            } else if matches!(role.as_str(), "assistant" | "reasoning") {
                if role == "reasoning" {
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::Reasoning,
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
                self.prepare_reveal(at, end, &text, role == "assistant", now, cx.reduce_motion());
                parser.set_text(self.reveals.get(&at).map_or(text.as_str(), PacedText::text));
                let tree = if self.reveals.get(&at).is_some_and(PacedText::behind)
                    || (self.streaming && end == self.source.len())
                {
                    parser.display_tree()
                } else {
                    parser.finish_display();
                    parser.tree().clone()
                };
                let mut word_cursor = 0;
                let mut cached = Vec::new();
                for (block_ix, block) in tree
                    .blocks
                    .iter()
                    .filter(|_| role != "reasoning" || self.expanded.contains(&at))
                    .enumerate()
                {
                    let (rows, words) = if let Some(old) = markdown_blocks
                        .get(block_ix)
                        .filter(|old| Arc::ptr_eq(&old.source, block))
                        .filter(|old| {
                            old.rows
                                .first()
                                .is_none_or(|row| row.word_start == word_cursor)
                        }) {
                        (old.rows.clone(), old.words)
                    } else {
                        let mut base = word_cursor;
                        let rows = markdown::rows(&block.block)
                            .into_iter()
                            .map(|mut row| {
                                row.word_start = base;
                                base += markdown::word_count(&row);
                                Arc::new(row)
                            })
                            .collect();
                        (rows, base - word_cursor)
                    };
                    for row in &rows {
                        self.rows.push(UiRow {
                            key: (0, 0),
                            body: Body::Markdown(row.clone()),
                            message,
                            first: false,
                            last: false,
                            work: false,
                            work_tail: false,
                            thought_phase: None,
                        });
                    }
                    word_cursor += words;
                    cached.push(RenderedBlock {
                        source: block.clone(),
                        rows,
                        words,
                    });
                }
                markdown_blocks = cached;
                if let Some(paced) = self.reveals.get_mut(&at) {
                    paced.words(word_cursor, now);
                }
            } else {
                let text_rows = if let Some(text) = display_text {
                    let mut transcript = native_code_core::transcript::Transcript::default();
                    transcript.begin("user");
                    transcript.append(&text);
                    transcript
                        .rows
                        .into_iter()
                        .map(|row| row.text)
                        .collect::<Vec<_>>()
                } else {
                    self.source[at..end]
                        .iter()
                        .filter(|r| r.role != "bot-system")
                        .map(|row| row.text.clone())
                        .collect()
                };
                if role == "user" {
                    user_link = text_rows.iter().enumerate().find_map(|(chunk, text)| {
                        parse_user_message_link(text).map(|link| (chunk, Arc::new(link)))
                    });
                }
                // `line-clamp-4`: a collapsed message shows its first lines only.
                // A message with a link preview is never clamped, as in React.
                let clamped = role == "user"
                    && user_link.is_none()
                    && !self.expanded_prompts.contains(&at)
                    && text_rows.len() > 1;
                if clamped {
                    self.clamped_prompts.insert(at);
                } else {
                    self.clamped_prompts.remove(&at);
                }
                let shown = if clamped { 1 } else { text_rows.len() };
                for text in text_rows.into_iter().take(shown) {
                    self.rows.push(UiRow {
                        key: (0, 0),
                        body: Body::Plain(text.into()),
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            }
            let mut prose_ordinal = 16;
            for row in &mut self.rows[first..] {
                if (role == "reasoning" && matches!(row.body, Body::Reasoning | Body::Markdown(_)))
                    || matches!(row.body, Body::Job { .. })
                {
                    row.thought_phase = phase
                        .filter(|_| grouped)
                        .map(|group| (group.start, group.last == at));
                }
                let ordinal = match row.body {
                    Body::WorkLine { .. } => 0,
                    Body::Phase { .. } => 1,
                    Body::Tool { .. } => 2,
                    Body::Connector(_) | Body::Job { .. } => 3,
                    Body::Reasoning => 4,
                    _ => {
                        let key = prose_ordinal;
                        prose_ordinal += 1;
                        key
                    }
                };
                row.key = (at, ordinal);
                // Unfolded work lays out like the answer: no rail, indent or
                // dimmed text. Tool groups keep their own connectors.
                row.work = self.fold_work
                    && has_work
                    && ready
                    && role != "visual"
                    // Connectors and web cards outlive a closed fold, so they
                    // stand on their own.
                    && !(turn_runs_apply && (card_tool || matches!(row.body, Body::Connector(_))))
                    && !activity.pinned.contains(&at)
                    && final_answer.is_some_and(|answer| at < answer)
                    && !matches!(row.body, Body::WorkLine { .. });
            }
            if let Some(row) = self.rows.get_mut(first) {
                row.first = true;
            }
            if self.rows.len() > first {
                self.rows.last_mut().unwrap().last = true;
            }
            let prompt_fingerprint = if role == "user" {
                measurements::prompt_fingerprint(&self.rows[first..], &attachments)
            } else {
                0
            };
            self.messages.push(Message {
                start: at,
                display_start: first,
                role,
                parser,
                markdown_blocks,
                user_link,
                // Only a settled turn folds its work under the receipt line.
                // While it streams, the newest reply is the answer so far but
                // still follows open tool rows, so it keeps prose's 12px gap
                // instead of jumping when the next tool or the end arrives.
                under_line: has_work
                    && final_answer == Some(at)
                    && self.fold_work
                    && !(self.streaming && turn_end == self.source.len()),
                turn: if self.bot {
                    self.bot_group_start(turn)
                } else {
                    turn
                },
                attachments,
                prompt_fingerprint,
            });
            self.reaction_anchors.entry(at).or_default();
            let last_prompt = self.source.iter().rposition(|r| r.is_prompt());
            if self.bot
                && is_prompt
                && self.bot_pending_joins_live_turn()
                && last_prompt.is_some_and(|p| end > p)
            {
                // The running turn keeps the user's messages together above its work.
                self.push_pending(at);
            }
            if self.bot && !is_prompt && end == turn_end {
                // Starting a provider precedes its hidden notification prompt.
                // Cards from the completed run stay in place during that gap.
                let settled = !(self.streaming
                    && turn_end == self.source.len()
                    && turn_end > self.live_start);
                if settled {
                    let mut documents = Vec::new();
                    for row in &self.source[self.prompt_start(turn)..turn_end] {
                        if row.role == "bot-document"
                            && let Ok(value) = serde_json::from_str::<serde_json::Value>(&row.text)
                        {
                            if let Some(old) =
                                documents.iter_mut().find(|old: &&mut serde_json::Value| {
                                    old["documentId"] == value["documentId"]
                                })
                            {
                                *old = value;
                            } else {
                                documents.push(value);
                            }
                        }
                    }
                    for (k, value) in documents.into_iter().enumerate() {
                        self.rows.push(UiRow {
                            key: (at, usize::MAX - 128 + k.min(60)),
                            body: Body::BotCard(value),
                            message,
                            first: false,
                            last: false,
                            work: false,
                            work_tail: false,
                            thought_phase: None,
                        });
                    }
                }
                // A thread the Bot opened appears at once, even while the Bot
                // is still working, so the user can follow it live.
                for (k, id) in launches.iter().copied().enumerate() {
                    if !launched.insert(id) {
                        continue;
                    }
                    self.rows.push(UiRow {
                        key: (at, usize::MAX - 64 + k.min(60)),
                        body: Body::Launch(id),
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            }
            if !self.bot && !is_prompt && end == turn_end && !self.document {
                for (k, id) in launches.iter().copied().enumerate() {
                    if !launched.insert(id) {
                        continue;
                    }
                    self.rows.push(UiRow {
                        key: (at, usize::MAX - 64 + k.min(60)),
                        body: Body::Launch(id),
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            }
            // Progress notes trail their turn without ending it.
            let ends_turn = end == turn_end
                || (self.bot && self.source[end..turn_end].iter().all(progress::is_note));
            if !self.document
                && !is_prompt
                && self.source[at].role != "bot-card"
                && self.source[at].role != native_code_core::transcript::attachments::ROLE
                && !reaction
                && ends_turn
                && !(self.bot && self.bot_next_run_continues(turn, turn_end))
            {
                let action_turn = if self.bot {
                    self.bot_group_start(turn)
                } else {
                    turn
                };
                self.rows.push(UiRow {
                    // Below any notes that trail the answer.
                    key: (
                        if end == turn_end { at } else { turn_end - 1 },
                        usize::MAX - 1,
                    ),
                    body: Body::Actions {
                        turn: action_turn,
                        complete: !self.streaming || end < self.source.len(),
                    },
                    message,
                    first: false,
                    last: false,
                    work: false,
                    work_tail: false,
                    thought_phase: None,
                });
                if self.bot && self.show_activity && self.activity_open.contains(&action_turn) {
                    self.rows.push(UiRow {
                        // The turn's first non-prompt row is stable while the
                        // turn streams, so the panel keeps one list row and
                        // does not re-animate on every live event.
                        key: (action_turn, usize::MAX),
                        body: Body::Activity { turn: action_turn },
                        message,
                        first: false,
                        last: false,
                        work: false,
                        work_tail: false,
                        thought_phase: None,
                    });
                }
            }
            at = end;
        }
        if tail_ok && !touched_groups.is_empty() {
            touched_groups.sort_unstable();
            touched_groups.dedup();
            for group_start in touched_groups {
                let Some(group) = activity.at(group_start) else {
                    continue;
                };
                let grouped =
                    group.steps > 1 || (group.calls.len() == 1 && !group.calls[0].is_milestone());
                let active = self.streaming
                    && (group.end == self.source.len() || last_awaiting == Some(group.end));
                // The member that used to close the phase loses its rail tail.
                let first_new = group.members().partition_point(|&at| at < source_start);
                if first_new > 0 {
                    let previous = group.members()[first_new - 1];
                    if let Some(msg_ix) = self
                        .messages
                        .partition_point(|m| m.start <= previous)
                        .checked_sub(1)
                        && self.messages[msg_ix].start == previous
                    {
                        let start_row = self.messages[msg_ix].display_start;
                        let end_row = self
                            .messages
                            .get(msg_ix + 1)
                            .map_or(self.rows.len(), |message| message.display_start)
                            .min(self.rows.len());
                        for ix in start_row..end_row {
                            if self.rows[ix].key.0 == previous
                                && let Body::Tool { tail, .. } = &mut self.rows[ix].body
                                && *tail
                            {
                                *tail = false;
                                self.list.remeasure_items(ix..ix + 1);
                                break;
                            }
                        }
                    }
                }
                if !grouped {
                    continue;
                }
                let expanded = self.phase_scrolls.contains_key(&group_start)
                    && !self
                        .phases
                        .get(&group_start)
                        .copied()
                        .unwrap_or(self.phase_opens(active));
                if active || expanded {
                    self.windowed_phases.insert(group_start);
                } else {
                    self.windowed_phases.remove(&group_start);
                }
                // A folded or hidden phase has no header row to refresh.
                let Some(msg_ix) = self
                    .messages
                    .partition_point(|m| m.start <= group_start)
                    .checked_sub(1)
                    .filter(|&ix| self.messages[ix].start == group_start)
                else {
                    continue;
                };
                let start_row = self.messages[msg_ix].display_start;
                let end_row = self
                    .messages
                    .get(msg_ix + 1)
                    .map_or(self.rows.len(), |message| message.display_start)
                    .min(self.rows.len());
                let Some(ix) = (start_row..end_row).find(|&ix| {
                    matches!(
                        &self.rows[ix].body,
                        Body::Phase { group: id, .. } if *id == group_start
                    )
                }) else {
                    continue;
                };
                let (title, icon) = if group.calls.is_empty() {
                    (if active { "Thinking…" } else { "Thought" }.into(), "minus")
                } else {
                    group.summary(active)
                };
                let done = group
                    .calls
                    .iter()
                    .filter(|call| call.state != ToolState::Running)
                    .count();
                let failed = group
                    .calls
                    .iter()
                    .filter(|call| matches!(call.state, ToolState::Failed | ToolState::Cancelled))
                    .count();
                if let Body::Phase {
                    title: old_title,
                    icon: old_icon,
                    active: old_active,
                    steps,
                    done: old_done,
                    failed: old_failed,
                    ..
                } = &mut self.rows[ix].body
                {
                    if *old_title != title
                        || *old_icon != icon
                        || *old_active != active
                        || *steps != group.steps
                        || *old_done != done
                        || *old_failed != failed
                    {
                        *old_title = title;
                        *old_icon = icon;
                        *old_active = active;
                        *steps = group.steps;
                        *old_done = done;
                        *old_failed = failed;
                        self.list.remeasure_items(ix..ix + 1);
                    }
                }
            }
        }
        self.push_live_step();
        self.push_running_jobs();
        self.prepared_parsers.clear();
        if self.bot && !self.rows.iter().any(|r| matches!(r.body, Body::Pending(_))) {
            self.push_pending(self.source.len());
        }
        if self.bot {
            // An accepted steer stays beside the original user prompt, both
            // while streaming and after the provider's final answer is saved.
            let messages = &self.messages;
            let pending_group = self.bot_pending_joins_live_turn().then(|| {
                let latest = self
                    .source
                    .iter()
                    .rposition(Row::is_prompt)
                    .map_or(0, |at| at + 1);
                self.bot_group_start(latest)
            });
            let tail = self.source.len();
            self.rows[display_start..].sort_by_key(|row| {
                let message = messages.get(row.message);
                let pending = matches!(row.body, Body::Pending(_));
                let activity = matches!(row.body, Body::Activity { .. } | Body::LiveStep { .. });
                let group = message
                    .map(|m| m.turn)
                    .or_else(|| pending.then_some(pending_group).flatten())
                    .unwrap_or(tail);
                (
                    group,
                    !(pending || message.is_some_and(|m| m.role == "user")),
                    activity,
                    row.key,
                )
            });
            bot_divider::insert(&mut self.rows, &self.messages, display_start);
        }
        self.push_saved_draft();
        let mut pinned_answers = HashMap::new();
        if !activity.pinned.is_empty() {
            let mut parked: HashMap<usize, Vec<UiRow>> = HashMap::new();
            let mut ordered = Vec::new();
            for row in self.rows.drain(display_start..) {
                let answer = self
                    .messages
                    .get(row.message)
                    .and_then(|message| self.fold_targets.get(&message.turn).copied().flatten());
                if activity.pinned.contains(&row.key.0)
                    && matches!(row.body, Body::Tool { .. })
                    && let Some(answer) = answer.filter(|answer| row.key.0 < *answer)
                {
                    pinned_answers.insert(row.key.0, answer);
                    parked.entry(answer).or_default().push(row);
                } else {
                    let mut due: Vec<_> = parked
                        .keys()
                        .copied()
                        .filter(|answer| *answer <= row.key.0)
                        .collect();
                    due.sort_unstable();
                    for answer in due {
                        ordered.extend(parked.remove(&answer).unwrap());
                    }
                    ordered.push(row);
                }
            }
            // A folded answer is always present; retain runs defensively if
            // a transient source patch has not made its prose row yet.
            let mut remaining: Vec<_> = parked.into_iter().collect();
            remaining.sort_by_key(|(answer, _)| *answer);
            for (_, runs) in remaining {
                ordered.extend(runs);
            }
            self.rows.extend(ordered);
        }
        // A phase and its nested steps are one sibling in the outer work tree.
        // Its final outer branch ends at the header, above the inner tool rail.
        let mut next_work_sibling = false;
        for row in self.rows[display_start..].iter_mut().rev() {
            row.work_tail = row.work && !next_work_sibling;
            if !row.in_phase() {
                next_work_sibling = row.work;
            }
        }
        let target = self.rows.split_off(display_start);
        let merged = if self.visible && !cx.reduce_motion() {
            let replaced_work = self
                .fold_targets
                .get(&current_turn)
                .copied()
                .flatten()
                .filter(|_| {
                    !self
                        .work_folds
                        .get(&current_turn)
                        .copied()
                        .unwrap_or(!self.fold_work)
                })
                .filter(|_| layout_changed)
                .map(|answer| current_turn..answer);
            if replaced_work.is_some() {
                // A replacement establishes a new block's baseline. The old
                // block's removed height is not a scroll animation to replay.
                self.follow.measured = None;
            }
            self.reconcile(old_rows, target, now, &pinned_answers, replaced_work)
        } else {
            self.motions.clear();
            target
        };
        self.phase_toggle = None;
        self.rows.extend(merged);
        if self.bot {
            let visible_panels: HashSet<usize> = self
                .rows
                .iter()
                .filter_map(|row| match row.body {
                    Body::Activity { turn } => Some(turn),
                    _ => None,
                })
                .collect();
            self.live_card = self.rows.iter().rev().find_map(|row| match row.body {
                Body::LiveStep { turn } => Some(turn),
                _ => None,
            });
            self.activity_panels.retain(|turn, _| {
                self.activity_open.contains(turn) || visible_panels.contains(turn)
            });
        }
        if !tail_ok {
            self.windowed_phases = self
                .rows
                .iter()
                .filter_map(|row| match row.body {
                    Body::Phase { group, active, .. }
                        if active
                            || (self.phase_scrolls.contains_key(&group)
                                && !self
                                    .phases
                                    .get(&group)
                                    .copied()
                                    .unwrap_or(self.phase_opens(active))) =>
                    {
                        Some(group)
                    }
                    _ => None,
                })
                .collect();
        }
        // A closing live phase keeps its bounded window for the exit. Once
        // settled, an explicitly opened group returns to virtualized rows.
        let opens_running = self.phase_opens(true);
        for (&group, scroll) in &mut self.phase_scrolls {
            let enabled = self.visible && self.rows.iter().any(|row| {
                matches!(row.body, Body::Phase { group: id, active: true, .. } if id == group)
            }) && self.phases.get(&group).copied().unwrap_or(opens_running);
            scroll.enable(enabled);
        }
        self.index_messages_from(display_start, message_ix);
        // Preserve surviving indices and scroll offsets while the tail reflows.
        let common = old_count.min(self.rows.len());
        self.measurements.rows_changed();
        for ix in display_start..common {
            let (old, after_receipt) = &old_layouts[ix - display_start];
            if !measurements::same_layout(old, &self.rows[ix])
                || *after_receipt != measurements::after_receipt(&self.rows, &self.messages, ix)
            {
                self.list.remeasure_items(ix..ix + 1);
            }
        }
        if old_count != self.rows.len() {
            self.list
                .splice(common..old_count, self.rows.len() - common);
        }
        self.list
            .remeasure_items(self.footer_ix()..self.footer_ix() + 1);
        if self.bot && display_start > 0 {
            // A new message can stack the one before it, changing its spacing.
            self.list
                .remeasure_items(display_start.saturating_sub(8)..display_start.min(common));
        }
        if !self.hover_rows.is_empty() {
            let keys: HashSet<_> = self.rows.iter().map(|r| r.key).collect();
            self.hover_rows.retain(|key, _| keys.contains(key));
        }
        if following {
            self.list.scroll_to_end();
        } else if let Some(key) = anchor {
            if let Some(item_ix) = self.rows.iter().position(|r| r.key == key) {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: offset.offset_in_item,
                });
            } else if let Some(turn) = anchor_turn {
                // The row being read folded away, such as tool calls joining
                // their turn's work line when the answer arrives. Stay in that
                // turn, on the nearest surviving row at or above it, else the
                // first below, rather than on whatever now holds the old
                // index or the index GPUI's splice moved the scroll to.
                let in_turn =
                    |r: &UiRow| self.messages.get(r.message).is_some_and(|m| m.turn == turn);
                let item_ix = self
                    .rows
                    .iter()
                    .rposition(|r| in_turn(r) && r.key <= key)
                    .or_else(|| self.rows.iter().position(|r| in_turn(r) && r.key > key));
                if let Some(item_ix) = item_ix {
                    self.list.scroll_to(ListOffset {
                        item_ix,
                        offset_in_item: px(0.),
                    });
                }
            }
        }
        // Start delegation-card clocks as soon as the transcript patch lands,
        // before the list/row layout asks for animation frames, so the first
        // painted frame already schedules the entrance instead of settling it.
        let cards: Vec<serde_json::Value> = self
            .rows
            .iter()
            .filter_map(|row| match &row.body {
                Body::BotCard(value)
                    if matches!(
                        value["type"].as_str(),
                        Some("delegation" | "delegation-reply")
                    ) =>
                {
                    Some(value.clone())
                }
                _ => None,
            })
            .collect();
        let reduce_motion = cx.reduce_motion();
        let card_now = Instant::now();
        for value in &cards {
            let _ = self.delegation_card_animation(value, card_now, reduce_motion);
        }
        self.prune_reveals(now);
    }
    fn prune_reveals(&mut self, now: Instant) {
        let latest = self
            .streaming
            .then(|| self.source.iter().rposition(|row| row.first))
            .flatten();
        self.reveals
            .retain(|at, reveal| Some(*at) == latest || reveal.active(now));
    }
    fn prepare_reveal(
        &mut self,
        at: usize,
        end: usize,
        text: &str,
        assistant: bool,
        now: Instant,
        reduced: bool,
    ) {
        if !self.reveals.contains_key(&at)
            && !(self.visible
                && self.smooth_reveal
                && !reduced
                && self.streaming
                && end == self.source.len()
                && at >= self.live_start
                && assistant)
        {
            return;
        }
        let paced = self.reveals.entry(at).or_insert_with(|| {
            PacedText::new(
                text,
                self.visible
                    && self.smooth_reveal
                    && !reduced
                    && self.streaming
                    && at >= self.live_start
                    && assistant,
                now,
            )
        });
        paced.update(text, now);
        if !self.visible || !self.smooth_reveal || reduced {
            paced.settle(now);
        }
        paced.step(now, self.streaming && end == self.source.len());
    }
    fn answer_visible(&self, answer: usize) -> bool {
        if self.source[answer].text.trim().is_empty() {
            return false;
        }
        if answer < self.live_start || !self.visible || !self.smooth_reveal {
            return true;
        }
        self.reveals
            .get(&answer)
            .is_none_or(|r| !r.text().trim().is_empty())
    }
    fn index_messages(&mut self) {
        let mut first = HashMap::new();
        for (ix, row) in self.rows.iter().enumerate() {
            first.entry(row.message).or_insert(ix);
        }
        let mut next = self.rows.len();
        for (ix, message) in self.messages.iter_mut().enumerate().rev() {
            if let Some(at) = first.get(&ix) {
                next = *at;
            }
            message.display_start = next;
        }
    }
    /// Reindex only the messages rebuilt from `message_ix` onward. Rows before
    /// `display_start` belong to earlier messages and were not touched.
    fn index_messages_from(&mut self, display_start: usize, message_ix: usize) {
        let mut first = HashMap::new();
        for (ix, row) in self.rows.iter().enumerate().skip(display_start) {
            first.entry(row.message).or_insert(ix);
        }
        let mut next = self.rows.len();
        for (ix, message) in self.messages.iter_mut().enumerate().rev() {
            if ix < message_ix {
                break;
            }
            if let Some(at) = first.get(&ix) {
                next = *at;
            }
            message.display_start = next;
        }
    }
    fn reconcile(
        &mut self,
        mut old: Vec<UiRow>,
        target: Vec<UiRow>,
        now: Instant,
        pinned_answers: &HashMap<usize, usize>,
        replaced_work: Option<std::ops::Range<usize>>,
    ) -> Vec<UiRow> {
        // Exit rows outlive a source patch, but message ordinals do not.
        let owners: HashMap<_, _> = self
            .messages
            .iter()
            .enumerate()
            .map(|(index, message)| (message.start, index))
            .collect();
        old.retain_mut(|row| {
            if let Some(&message) = owners.get(&row.key.0) {
                row.message = message;
                true
            } else {
                self.motions.remove(&row.key);
                false
            }
        });
        let phase_toggle = self.phase_toggle.take();
        if old.is_empty() && !self.streaming && self.motions.is_empty() {
            return target;
        }
        let order = |row: &UiRow| {
            if matches!(row.body, Body::Tool { .. })
                && let Some(&answer) = pinned_answers.get(&row.key.0)
            {
                (answer, 0, row.key.0, row.key.1)
            } else {
                (row.key.0, 1, row.key.0, row.key.1)
            }
        };
        // Source keys stay stable when runs are lifted below the work. The
        // answer boundary can advance between renders, so place outgoing
        // commentary in the fold above the pinned stack before merging it.
        old.sort_by_key(&order);
        let wanted: HashSet<_> = target.iter().map(|r| r.key).collect();
        let previous: HashMap<_, _> = old.iter().enumerate().map(|(ix, r)| (r.key, ix)).collect();
        let mut merged = Vec::new();
        let mut cursor = 0;
        let source = &self.source;
        let windowed = &self.windowed_phases;
        let show_activity = self.show_activity;
        let keep_old = |row: &UiRow, motions: &mut HashMap<_, Motion>| -> bool {
            // Turning Bot activity off removes an open panel immediately,
            // even while motion is enabled, instead of leaving an exit card.
            if matches!(row.body, Body::Activity { .. }) && !show_activity {
                motions.remove(&row.key);
                return false;
            }
            // "Show less" hides the rest of a message at once, as in React.
            if matches!(row.body, Body::Plain(_))
                && wanted.contains(&(row.key.0, 16))
                && source.get(row.key.0).is_some_and(|r| r.role == "user")
            {
                return false;
            }
            if matches!(
                row.body,
                Body::Actions { .. }
                    | Body::BotDivider
                    | Body::Pending(_)
                    | Body::Launch(_)
                    | Body::SavedDraft
                    | Body::RunningJob(_)
                    | Body::LiveStep { .. }
            ) {
                return false;
            }
            if wanted.contains(&row.key) {
                return false;
            }
            // React replaces the live prose/work block when its answer moves
            // on. Keeping both blocks in layout for an exit animation can
            // temporarily overflow an otherwise short anchored turn.
            // Explicit disclosure toggles still animate in place.
            if replaced_work
                .as_ref()
                .is_some_and(|range| range.contains(&row.key.0))
            {
                motions.remove(&row.key);
                return false;
            }
            let motion = motions.entry(row.key).or_insert_with(|| {
                if let Some(group) = row
                    .phase_group()
                    .filter(|g| Some(*g) == phase_toggle || windowed.contains(g))
                {
                    Motion::phase(group, false, now)
                } else {
                    Motion::new(false, false, now)
                }
            });
            if motion.opening {
                *motion = motion.redirect(false, now);
            }
            !motion.finished(now)
        };
        for row in target {
            // Outgoing work stays above the new final answer during its exit.
            // New rows have no previous index to anchor the old suffix to.
            while cursor < old.len() && order(&old[cursor]) < order(&row) {
                if keep_old(&old[cursor], &mut self.motions) {
                    merged.push(old[cursor].clone());
                }
                cursor += 1;
            }
            if let Some(&at) = previous.get(&row.key) {
                if at >= cursor {
                    for old in &old[cursor..at] {
                        if keep_old(old, &mut self.motions) {
                            merged.push(old.clone());
                        }
                    }
                    cursor = at + 1;
                }
                if self.motions.get(&row.key).is_some_and(|m| !m.opening) {
                    let motion = self.motions[&row.key].redirect(true, now);
                    self.motions.insert(row.key, motion);
                }
            } else {
                let unseen = if matches!(row.body, Body::Tool { .. }) {
                    self.seen_steps.insert(row.key.0)
                } else {
                    false
                };
                let phase = row.phase_group().filter(|g| Some(*g) == phase_toggle);
                let step = phase.is_none()
                    && self.streaming
                    && row.key.0 >= self.live_start
                    && unseen
                    && !row.work;
                if step
                    || matches!(
                        row.body,
                        Body::Tool { .. }
                            | Body::Connector(_)
                            | Body::Job { .. }
                            | Body::Reasoning
                            | Body::Interjection(_)
                            | Body::Artifact(_)
                            | Body::Activity { .. }
                    )
                    || self.expanded.contains(&row.key.0)
                    || row.work
                {
                    let mut motion = phase.map_or_else(
                        || Motion::new(true, step, now),
                        |group| Motion::phase(group, true, now),
                    );
                    if step {
                        let group = match row.body {
                            Body::Tool { group, .. } => group.unwrap_or(row.key.0),
                            _ => row.key.0,
                        };
                        let start = self.step_queue.get(&group).copied().unwrap_or(now).max(now);
                        let wait = start.duration_since(now).as_secs_f32();
                        let pace = (0.48 * ((2. - wait) / (2. - 0.96)).min(1.)).max(0.16);
                        motion.start = start;
                        motion.duration = std::time::Duration::from_secs_f32(pace);
                        self.step_queue.insert(group, start + motion.duration);
                    }
                    self.motions.insert(row.key, motion);
                }
            }
            merged.push(row);
        }
        for row in &old[cursor..] {
            if keep_old(row, &mut self.motions) {
                merged.push(row.clone());
            }
        }
        merged
    }
    /// Delegation and launch cards whose entrance or status transition is
    /// still running.
    fn motions_have_delegation(&self, now: Instant) -> bool {
        self.delegation_motions
            .values()
            .chain(self.launch_motions.values())
            .chain(self.job_motions.values())
            .any(|state| state.animating_at(now))
    }
    fn schedule_frame(&mut self, resized: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.visible || cx.reduce_motion() || self.frame_scheduled {
            return;
        }
        let now = Instant::now();
        let smooth = resized
            || !self.motions.is_empty()
            || self.agent_panels.animating()
            || self
                .prompt_rise
                .is_some_and(|(_, born)| born.elapsed().as_secs_f32() < 0.88)
            || self.burst.is_some_and(|burst| burst.active(now))
            || self.motions_have_delegation(now)
            || self.chat_animating();
        if smooth {
            self.frame_scheduled = true;
            let due = self.last_motion_frame.map(|at| at + MOTION_FRAME);
            motion_frame(cx.entity().downgrade(), due, window);
        } else if self.stream_animating(now) {
            // Stream presentation keeps the shared 30Hz budget. Pure fade
            // frames reuse the parsed blocks, prepared text and measured rows.
            self.frame_scheduled = true;
            let view = cx.entity().downgrade();
            crate::pulse::request_frame(crate::pulse::Rate::Smooth, window, cx, move |cx| {
                let _ = view.update(cx, |this, cx| this.animate_frame(cx));
            });
        }
    }
    fn animate_frame(&mut self, cx: &mut Context<Self>) {
        self.last_motion_frame = Some(Instant::now());
        self.frame_scheduled = false;
        // A frame queued before switching tabs must not invalidate the hidden
        // transcript's retained layout or advance its presentation animations.
        if !self.visible {
            return;
        }
        let mut changed_phases = HashSet::new();
        // Revealing words keeps every size but the revealed rows', which
        // measure again by their content; anything else here resizes rows.
        let mut resized = self.agent_panels.animating() || !self.motions.is_empty();
        for start in self.agent_panels.animate() {
            for (ix, row) in self.rows.iter().enumerate() {
                if row.key.0 == start {
                    self.list.remeasure_items(ix..ix + 1);
                    changed_phases.extend(row.phase_group());
                }
            }
        }
        let now = Instant::now();
        let mut changed = None;
        for (&at, reveal) in &mut self.reveals {
            if reveal.step(now, self.streaming) {
                changed = Some(changed.map_or(at, |old: usize| old.min(at)));
            }
        }
        if let Some(start) = changed {
            let latest = self.source.iter().rposition(|row| row.first).unwrap_or(0);
            let tail = start == latest
                && self
                    .source
                    .get(start)
                    .is_some_and(|row| row.role == "assistant");
            self.rebuild_rows_inner(start, tail, cx);
        }
        let mut removed = Vec::new();
        let offset = self.list.logical_scroll_top();
        let anchor = (!self.list.is_following_tail())
            .then(|| self.rows.get(offset.item_ix).map(|r| r.key))
            .flatten();
        for (ix, row) in self.rows.iter().enumerate() {
            if let Some(motion) = self.motions.get(&row.key) {
                changed_phases.extend(row.phase_group());
                if motion.finished(now) && !motion.opening {
                    removed.push(ix);
                } else {
                    self.list.remeasure_items(ix..ix + 1);
                }
            }
        }
        for (ix, row) in self.rows.iter().enumerate() {
            if matches!(row.body, Body::Phase { group, .. } if changed_phases.contains(&group) && self.windowed_phase(group))
            {
                self.list.remeasure_items(ix..ix + 1);
            }
        }
        for ix in removed.into_iter().rev() {
            let row = self.rows.remove(ix);
            if let Body::Activity { turn } = row.body
                && !self.activity_open.contains(&turn)
            {
                self.activity_panels.remove(&turn);
            }
            self.list.splice(ix..ix + 1, 0);
        }
        if let Some(key) = anchor
            && let Some(item_ix) = self.rows.iter().position(|r| r.key == key)
            && item_ix != offset.item_ix
        {
            self.list.scroll_to(ListOffset {
                item_ix,
                offset_in_item: offset.offset_in_item,
            });
        }
        self.motions.retain(|_, motion| !motion.finished(now));
        self.burst = self.burst.filter(|burst| burst.active(now));
        self.entrances
            .retain(|_, born| now.duration_since(*born).as_secs_f32() < 0.4);
        self.pending_entrances
            .retain(|_, born| now.duration_since(*born).as_secs_f32() < 0.4);
        self.prune_reveals(now);
        for (_, born) in self.reactions.values_mut() {
            if born.is_some_and(|b| now.duration_since(b).as_secs_f32() >= 0.4) {
                *born = None;
            }
        }
        self.list
            .remeasure_items(self.footer_ix()..self.footer_ix() + 1);
        self.index_messages();
        resized |= self.agent_panels.animating() || !self.motions.is_empty();
        if resized {
            cx.notify();
        } else {
            cx.notify_paint();
        }
    }
    fn highlight(&mut self, fence: &Arc<Fence>, cx: &mut Context<Self>) {
        if self.highlights.contains_key(&fence.key) || self.highlighting.contains(&fence.key) {
            return;
        }
        // Replace an obsolete queued version of a growing fence before it starts.
        self.highlight_queue.retain(|queued| {
            let obsolete =
                fence.language == queued.language && fence.code.starts_with(queued.code.as_ref());
            if obsolete {
                self.highlighting.remove(&queued.key);
            }
            !obsolete
        });
        if self.highlight_queue.len() >= 8 {
            return;
        }
        self.highlighting.insert(fence.key);
        self.highlight_queue.push_back(fence.clone());
        self.pump_highlights(cx);
    }
    fn pump_highlights(&mut self, cx: &mut Context<Self>) {
        if self.highlight_active {
            return;
        }
        let Some(fence) = self.highlight_queue.pop_front() else {
            return;
        };
        self.highlight_active = true;
        let epoch = self.highlight_epoch;
        let key = fence.key;
        let bytes = fence.code.len();
        let code = fence.code.to_string();
        let language = fence.language.clone();
        let task = cx.background_executor().spawn(async move {
            crate::syntax::highlight(HighlightRequest {
                source: &code,
                path: None,
                fence_tag: Some(&language),
            })
            .ok()
            .map(Arc::new)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.highlight_epoch != epoch {
                    return;
                }
                this.highlighting.remove(&key);
                this.highlight_active = false;
                let bytes = if result.is_some() { bytes } else { 0 };
                while this.highlight_order.len() >= 100 || this.highlight_bytes + bytes > 500_000 {
                    let Some((key, bytes)) = this.highlight_order.pop_front() else {
                        break;
                    };
                    this.highlights.remove(&key);
                    this.highlight_bytes -= bytes;
                }
                // Oversized fences stay readable without retaining their tokens.
                this.highlight_order.push_back((key, bytes.min(500_000)));
                this.highlight_bytes += bytes.min(500_000);
                this.highlights
                    .insert(key, if bytes <= 500_000 { result } else { None });
                this.pump_highlights(cx);
                cx.notify();
            });
        })
        .detach();
    }
    fn code(
        &mut self,
        fence: Arc<Fence>,
        lines: std::ops::Range<usize>,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        self.highlight(&fence, cx);
        let first = lines.start == 0;
        let last = lines.end == fence.lines.len();
        let key = fence.key;
        let code = fence.code.clone();
        let copied = self.copied == Some(key);
        let file_link = fence.path.as_ref().map(|raw| {
            let (path, location) = crate::file_editor::file_location(
                raw,
                self.file_link_base.as_deref().unwrap_or(""),
            );
            let (line, column) = location.unwrap_or((fence.start_line, 1));
            format!("{path}:{line}:{column}")
        });
        div()
            .relative()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .rounded_t(px(if first { 12. } else { 0. }))
            .rounded_b(px(if last { 12. } else { 0. }))
            .border_x_1()
            .when(first, |d| d.border_t_1())
            .when(last, |d| d.border_b_1())
            .border_color(content(0.09))
            .bg(content(0.05))
            .when(first, |d| {
                d.child(
                    div()
                        .when(!fence.label.is_empty(), |d| {
                            d.min_h(px(36.))
                                .bg(content(0.025))
                                .border_b_1()
                                .border_color(content(0.07))
                        })
                        .when(fence.label.is_empty(), |d| {
                            d.absolute().top(px(6.)).right(px(6.))
                        })
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_size(px(12.))
                        .text_color(content(0.72))
                        .when(!fence.label.is_empty(), |d| {
                            let extension = match fence.language.as_str() {
                                "rust" => "rs",
                                "javascript" => "js",
                                "typescript" => "ts",
                                "python" => "py",
                                "bash" | "shell" => "sh",
                                "markdown" => "md",
                                other => other,
                            };
                            let file = if fence.label.contains('.') {
                                fence.label.clone()
                            } else {
                                format!("code.{extension}")
                            };
                            d.child(crate::activity::file_icon(&file, 16.))
                        })
                        .child(
                            div()
                                .id(("code-file-link", ix))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when_some(file_link, |d, path| {
                                    let menu_path = path.clone();
                                    d.role(Role::Link)
                                        .cursor_pointer()
                                        .hover(|s| s.text_color(rgb(0x7dd3fc)))
                                        .on_click(move |event, window, cx| {
                                            if event.click_count() == 1 {
                                                window.dispatch_action(
                                                    Box::new(crate::file_editor::OpenPath(
                                                        path.clone(),
                                                    )),
                                                    cx,
                                                );
                                            }
                                        })
                                        .on_mouse_down(
                                            gpui::MouseButton::Right,
                                            move |event, window, cx| {
                                                markdown::link_menu(
                                                    &menu_path,
                                                    event.position,
                                                    window,
                                                    cx,
                                                );
                                                cx.stop_propagation();
                                            },
                                        )
                                })
                                .child(fence.label.clone()),
                        )
                        .child(
                            icon_button(
                                "copy-code",
                                if copied { "Copied" } else { "Copy code" },
                                if copied { "check" } else { "copy" },
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        code.strip_suffix("\r\n")
                                            .or_else(|| code.strip_suffix('\n'))
                                            .unwrap_or(&code)
                                            .to_owned(),
                                    ));
                                    this.copied = Some(key);
                                    cx.notify();
                                    cx.spawn(async move |this, cx| {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_millis(1500))
                                            .await;
                                        let _ = this.update(cx, |this, cx| {
                                            if this.copied == Some(key) {
                                                this.copied = None;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .detach();
                                },
                            )),
                        ),
                )
            })
            .child(
                div()
                    .id(("code-scroll", ix))
                    .overflow_x_scroll()
                    .w_full()
                    .py(px(11.))
                    .pr_2()
                    .child(markdown::code_lines_selected_scaled(
                        &fence,
                        lines,
                        self.highlights.get(&key).and_then(|v| v.as_deref()),
                        self.search_match.as_ref().map_or("", |(_, q)| q.as_str()),
                        self.search_match
                            .as_ref()
                            .is_some_and(|(start, _)| *start == self.rows[ix].key.0),
                        self.text_selection(
                            self.rows[ix].key,
                            self.messages[self.rows[ix].message].start,
                            self.messages[self.rows[ix].message].role == "assistant",
                            cx,
                        ),
                        self.text_scale,
                    )),
            )
            .into_any_element()
    }
    fn row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.rendered += 1;
        if let Some(group) = self.rows[ix].phase_group()
            && self.windowed_phase(group)
        {
            // Keep source/list indices stable for message anchors, selection
            // and reconciliation. The phase header owns these rows' layout
            // while live; settled, opened history is virtualized normally.
            return div().h_0().into_any_element();
        }
        if let Body::Phase { group, active, .. } = self.rows[ix].body
            && self.windowed_phase(group)
        {
            return self.phase_window(ix, group, active, window, cx);
        }
        match self.rows[ix].body {
            Body::SavedDraft => return self.saved_draft_row(cx),
            Body::Pending(i) => return self.pending_row(i, cx),
            Body::Launch(id) => return self.launch_row(ix, id, cx),
            Body::RunningJob(i) => return self.running_job_row(i, cx),
            _ => {}
        }
        let group = self.motions.get(&self.rows[ix].key).and_then(|m| m.group);
        if let Some(group) = group
            && self
                .phase_layouts
                .get(&group)
                .is_none_or(|layout| layout.width != self.viewport.size.width)
        {
            // Measure once per content/width change while the body moves.
            // Retain individual list items so settled history stays virtualized.
            let indices: Vec<_> = self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| {
                    self.motions
                        .get(&row.key)
                        .is_some_and(|m| m.group == Some(group))
                })
                .map(|(ix, _)| ix)
                .collect();
            let mut layout = PhaseLayout {
                width: self.viewport.size.width,
                height: 0.,
                rows: HashMap::new(),
            };
            for ix in indices {
                let natural = self.row_body(ix, false, window, cx).layout_as_root(
                    size(
                        AvailableSpace::Definite(layout.width),
                        AvailableSpace::MinContent,
                    ),
                    window,
                    cx,
                );
                let height = f32::from(natural.height);
                layout
                    .rows
                    .insert(self.rows[ix].key, (layout.height, height));
                layout.height += height;
            }
            self.phase_layouts.insert(group, layout);
        }
        self.row_body(ix, true, window, cx)
    }
    fn windowed_phase(&self, group: usize) -> bool {
        self.windowed_phases.contains(&group)
    }
    /// The row of the job reported at `source_start`, when it is on screen.
    fn job_row_ix(&self, source_start: usize) -> Option<usize> {
        self.rows.iter().position(|row| {
            matches!(row.body, Body::Job { .. } | Body::Interjection(_))
                && row.key.0 == source_start
        })
    }
    /// Opens a job's detail and scrolls to it, unfolding whatever holds it.
    /// The Workers popover uses it to open a recent job.
    pub(crate) fn open_notice_detail(&mut self, source_start: usize, cx: &mut Context<Self>) {
        if source_start >= self.source.len() {
            return;
        }
        let Some(ix) = self.job_row_ix(source_start) else {
            return;
        };
        let key = format!("notice:{source_start}");
        if !self.agent_panels.part_open(&key, false) {
            self.toggle_agent_part(key, true, source_start, cx);
        }
        self.scroll_to_row(ix, cx);
    }
    fn scroll_to_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.list.pause_following_tail();
        self.list.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
        cx.notify();
    }
    pub(crate) fn jump_to_latest(&mut self, cx: &mut Context<Self>) {
        self.jump_to_bottom(cx);
    }
    fn phase_window(
        &mut self,
        ix: usize,
        group: usize,
        active: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let header = self.row_body(ix, true, window, cx);
        let open = self
            .phases
            .get(&group)
            .copied()
            .unwrap_or(self.phase_opens(active));
        let indices: Vec<_> = (ix + 1..self.rows.len())
            .take_while(|&i| self.rows[i].phase_group() == Some(group))
            .collect();
        let progress = indices
            .iter()
            .find_map(|&i| {
                self.motions
                    .get(&self.rows[i].key)
                    .filter(|m| m.group == Some(group))
                    .map(|m| m.value(self.frame_now))
            })
            .unwrap_or((1., 1.));
        let mut steps = div().w_full().min_w_0().flex().flex_col();
        for i in indices {
            steps = steps.child(self.row_body(i, true, window, cx));
        }
        let body = live_phase::live_phase(
            steps.into_any_element(),
            self.phase_scrolls.entry(group).or_default(),
            live_phase::max_height(window),
            active && open && self.visible,
            cx,
        );
        div()
            .id(("phase-window", group))
            .w_full()
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .w_full()
                    .overflow_hidden()
                    .opacity(progress.1)
                    .child(Disclosure::new(body, self.viewport.size.width, progress.0)),
            )
            .into_any_element()
    }
    /// The first reply the user sent after `message`, queued ones included,
    /// which answers any choices that message offered.
    fn reply_after(&self, message: usize) -> Option<String> {
        self.messages
            .get(message + 1..)?
            .iter()
            .find(|m| m.role == "user")
            .and_then(|m| self.source.get(m.start))
            .map(|row| row.text.clone())
            .or_else(|| self.pending.first().map(|p| p.text.to_string()))
    }
    fn row_body(
        &mut self,
        ix: usize,
        animate: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let row = self.rows[ix].clone();
        if row.message >= self.messages.len() {
            return div().into_any_element();
        }
        let prompt_width = self.split_prompt_width(ix, window);
        let message = &self.messages[row.message];
        let message_role = message.role.clone();
        let user = message.role == "user";
        let stacked = user && self.bot && self.stacks_on_next(message.start);
        let message_turn = message.turn;
        let error = message.role == "error";
        let reasoning = message.role == "reasoning";
        let message_start = message.start;
        let first = row.first;
        let last = row.last;
        // The final answer is under the receipt even while its expanded work
        // is leaving. Its padding must not change when those rows are removed.
        let after_receipt = message.under_line
            || (ix > 0 && matches!(self.rows[ix - 1].body, Body::WorkLine { .. }));
        let first_prose = row.key.1 == 16;
        let nested_phase = row.in_phase();
        let thought_header = matches!(row.body, Body::Reasoning | Body::Job { .. });
        let attachments = message.attachments.clone();
        // A Bot's chat shows sent images above the bubble, like photos in a
        // messaging app; only other files stay inside it.
        let (photos, bubble_files) = if user && first && (self.bot || self.chat_layout) {
            // Photos leave the bubble as framed multimedia cards above it, in
            // Bot chats and in the chat layout alike; only files stay inside.
            attachments::split_photos(&attachments)
        } else {
            (Vec::new(), attachments.to_vec())
        };
        let photo_body = (!photos.is_empty())
            .then(|| self.photo_row(&photos, &format!("sent-{message_start}"), cx));
        let attachment_body = (user && first && !bubble_files.is_empty())
            .then(|| self.attachment_row(&bubble_files, &format!("sent-{message_start}"), cx));
        let step_opacity = self
            .motions
            .get(&row.key)
            .filter(|m| m.step)
            .map_or(1., |m| m.value(self.frame_now).1);
        let is_tool = matches!(
            row.body,
            Body::Tool { .. }
                | Body::Phase { .. }
                | Body::Reasoning
                | Body::Connector(_)
                | Body::Job { .. }
        );
        // A row on a surface sets its own distance to what is around it.
        let seat = matches!(row.body, Body::Connector(_))
            .then(|| activity_row::seat(&self.rows, ix, self.inline_activity));
        // The assistant's prose reads as one rounded graphite bubble in the
        // chat layout (Bot chats included): each contiguous run of markdown
        // rows in an assistant message shares a 18px-radius surface with 15px
        // prose on a 1.5 line height. Work rails, reasoning and errors keep
        // their own look.
        let card_prose = !user
            && !reasoning
            && !error
            && !row.work
            && row.thought_phase.is_none()
            && self.chat_layout
            && matches!(row.body, Body::Markdown(..));
        let card_run = |at: usize| {
            self.rows.get(at).is_some_and(|r| {
                r.message == row.message
                    && !r.work
                    && r.thought_phase.is_none()
                    && matches!(r.body, Body::Markdown(..))
            })
        };
        let card_first = card_prose && (ix == 0 || !card_run(ix - 1));
        let card_last = card_prose && !card_run(ix + 1);
        let body = match row.body {
            Body::GitAction(card) => self.git_card_row(&card, message_start, cx),
            Body::RemotePlan(plan) => self.remote_plan_card(&plan, cx),
            Body::Visual(document) => self.visual_row(message_start, document, cx),
            Body::Artifact(reference) => self.artifact_row(message_start, reference, cx),
            Body::Interjection(note) => self.note_card(&note, message_start, cx),
            Body::Connector(run) => {
                let seat = seat.expect("seated above");
                self.connector_row(&run, seat, cx)
            }
            Body::Job { note, origin } => self.job_row(&note, origin.as_deref(), message_start, cx),
            Body::BotCard(ref value) => {
                let chosen = self.reply_after(row.message);
                let delegation = matches!(
                    value["type"].as_str(),
                    Some("delegation" | "delegation-reply")
                );
                let motion = if delegation {
                    self.delegation_card_animation(value, self.frame_now, cx.reduce_motion())
                } else {
                    Default::default()
                };
                let expanded = value["id"]
                    .as_str()
                    .is_some_and(|id| self.expanded_delegations.contains(id));
                crate::bots::cards::render(value, chosen.as_deref(), motion, expanded, cx)
            }
            Body::BotDivider => bot_divider::render(),
            Body::Pending(_) | Body::Launch(_) | Body::SavedDraft | Body::RunningJob(_) => {
                div().into_any_element()
            }
            Body::Actions { turn, complete } => {
                // stacked user messages keep their existing spacing.
                let before_user = self.bot
                    && ix > 0
                    && matches!(self.rows[ix - 1].body, Body::Markdown(_))
                    && self.messages[self.rows[ix - 1].message].role == "assistant"
                    && self.rows.get(ix + 1).is_some_and(|next| {
                        matches!(next.body, Body::Pending(_))
                            || (matches!(next.body, Body::Plain(_))
                                && self.messages[next.message].role == "user")
                    });
                self.response_actions(turn, message_start, complete, before_user, cx)
            }
            Body::Activity { turn } => self.activity_panel_row(turn, message_start, cx),
            Body::Progress { turn } => self.progress_row(turn, cx),
            Body::LiveStep { turn } => self.live_step_row(turn, cx),
            Body::WorkLine { turn, .. } if self.bot => self.bot_turn_header(turn, cx),
            Body::WorkLine {
                turn,
                expandable,
                failed,
            } => {
                let live = self.streaming
                    && message_start >= self.live_start
                    && self.source[message_start..].iter().all(|r| !r.is_prompt());
                let elapsed = if live {
                    self.started.map(|at| at.elapsed())
                } else {
                    self.elapsed.get(&turn).copied().or_else(|| {
                        self.turns
                            .get(&turn)
                            .filter(|info| info.has_duration())
                            .map(|info| std::time::Duration::from_millis(info.duration_ms))
                    })
                };
                let model = self
                    .turns
                    .get(&turn)
                    .map(|info| info.model.trim())
                    .filter(|model| !model.is_empty())
                    .or_else(|| live.then_some(self.model.as_str()));
                let title = work_title(
                    model,
                    elapsed.map(|duration| duration.as_millis() as u64),
                    live,
                );
                let open = self
                    .work_folds
                    .get(&turn)
                    .copied()
                    .unwrap_or(!self.fold_work);
                let label = if expandable {
                    if open {
                        "Hide the work".into()
                    } else {
                        "Show the work".into()
                    }
                } else {
                    title.clone()
                };
                let provider: SharedString = self
                    .turns
                    .get(&turn)
                    .map(|info| info.provider.as_str())
                    .filter(|provider| !provider.is_empty())
                    .unwrap_or(self.provider.as_str())
                    .to_owned()
                    .into();
                let work_tile = self
                    .work_tiles
                    .entry(turn)
                    .or_insert_with(|| cx.new(|_| crate::phase_tile::PhaseTile::new(turn)))
                    .clone();
                // Only a fold that opens shows the chevron; a header that just
                // labels unfolded work keeps the logo.
                work_tile.update(cx, |tile, cx| {
                    tile.set(
                        crate::phase_tile::Mark::Provider(provider),
                        false,
                        open && expandable,
                        if open { 1. } else { 0. },
                        cx,
                    )
                });
                div()
                    .id(("work-fold", turn))
                    .role(if expandable {
                        Role::Button
                    } else {
                        Role::Label
                    })
                    .aria_label(label)
                    .aria_expanded(open)
                    .group("work-fold")
                    .rounded(px(6.))
                    .when(expandable, |d| {
                        d.focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .focus_visible(|s| {
                                s.shadow(vec![crate::primitives::focus_ring_shadow()])
                            })
                    })
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py_1()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(content(0.5))
                    // The provider's tile; an open fold turns it into the
                    // chevron, as a tool group's tile does.
                    .child(
                        work_tile.clone().cached(
                            StyleRefinement::default()
                                .w(px(crate::tab_tile::ACTIVITY_TILE.w))
                                .h(px(crate::tab_tile::ACTIVITY_TILE.h))
                                .flex_shrink_0(),
                        ),
                    )
                    .when(expandable, |d| {
                        let tile = work_tile.clone();
                        d.on_hover(move |hovered: &bool, _, cx| {
                            tile.update(cx, |tile, cx| tile.hover(*hovered, cx));
                        })
                    })
                    .child(div().min_w_0().flex_1().truncate().child(
                        if live && !cx.reduce_motion() {
                            crate::activity::shimmer(
                                title,
                                self.started.map_or(0., |s| s.elapsed().as_secs_f32()),
                            )
                        } else {
                            div().child(title).into_any_element()
                        },
                    ))
                    .when(expandable, |d| d.hover(|s| s.text_color(content(0.8))))
                    .when(expandable && !open && failed > 0, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "work-failed".into())
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(content(0.5))
                                .child(format!("{failed} failed")),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if expandable {
                            this.work_folds.insert(turn, !open);
                            this.list.pause_following_tail();
                            this.rebuild(turn, cx);
                        }
                    }))
                    .into_any_element()
            }
            Body::Phase {
                title,
                group,
                icon: glyph,
                active,
                steps,
                done,
                failed,
            } => {
                let open = self
                    .phases
                    .get(&group)
                    .copied()
                    .unwrap_or(self.phase_opens(active));
                let rotation = self
                    .motions
                    .values()
                    .find(|m| m.group == Some(group))
                    .map_or(if open { 1. } else { 0. }, |m| m.rotation(self.frame_now));
                let phase_tile = self
                    .phase_tiles
                    .entry(group)
                    .or_insert_with(|| cx.new(|_| crate::phase_tile::PhaseTile::new(group)))
                    .clone();
                let spinning = active && !cx.reduce_motion();
                // A running phase keeps its spinner unless pointed at.
                phase_tile.update(cx, |tile, cx| {
                    tile.set(
                        crate::phase_tile::Mark::Work(glyph),
                        spinning,
                        open && !active,
                        rotation,
                        cx,
                    )
                });
                div()
                    .id(("phase", group))
                    .role(Role::Button)
                    .aria_label(format!(
                        "{} the steps for {title}",
                        if open { "Hide" } else { "Show" }
                    ))
                    .aria_expanded(open)
                    .group("activity-phase")
                    .rounded(px(6.))
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .focus_visible(|s| s.shadow(vec![crate::primitives::focus_ring_shadow()]))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py_1()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(content(0.5))
                    // The tile animates itself; the transcript only tells it
                    // what the phase is doing.
                    .child(
                        phase_tile.clone().cached(
                            StyleRefinement::default()
                                .w(px(crate::tab_tile::ACTIVITY_TILE.w))
                                .h(px(crate::tab_tile::ACTIVITY_TILE.h))
                                .flex_shrink_0(),
                        ),
                    )
                    .child(div().min_w_0().flex_1().truncate().child(
                        if active && !cx.reduce_motion() {
                            crate::activity::shimmer(
                                title,
                                self.started.map_or(0., |s| s.elapsed().as_secs_f32()),
                            )
                        } else {
                            div().child(title).into_any_element()
                        },
                    ))
                    // Progress while the steps run, the total once they settle,
                    // and a failure count whenever a step did not succeed.
                    .when(steps > 1 || failed > 0, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .flex_shrink_0()
                                .when(failed > 0, |d| {
                                    d.child(
                                        div()
                                            .debug_selector(|| "phase-failed".into())
                                            .h(px(18.))
                                            .px(px(8.))
                                            .rounded_full()
                                            .bg(crate::theme::status_fail().opacity(0.14))
                                            .flex()
                                            .items_center()
                                            .text_size(px(11.))
                                            .text_color(crate::theme::status_fail())
                                            .child(if failed == 1 {
                                                "Failed".into()
                                            } else {
                                                format!("{failed} failed")
                                            }),
                                    )
                                })
                                .when(steps > 1, |d| {
                                    d.child(div().debug_selector(|| "phase-steps".into()).child(
                                        crate::primitives::chip(if active {
                                            format!("{done}/{steps}")
                                        } else {
                                            format!("{steps} steps")
                                        }),
                                    ))
                                }),
                        )
                    })
                    .hover(|s| s.text_color(content(0.8)))
                    .on_hover({
                        let tile = phase_tile.clone();
                        move |hovered: &bool, _, cx| {
                            tile.update(cx, |tile, cx| tile.hover(*hovered, cx));
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_phase(group, !open, cx);
                    }))
                    .into_any_element()
            }
            Body::Tool {
                call,
                group,
                tail,
                live,
                web_group,
            } => {
                // A lone step leads with the spinner its phase header shows once
                // a second step joins it. It keeps spinning after it settles,
                // until whatever comes next arrives, so the hand-off to the
                // group header never drops the loader.
                let card = matches!(
                    call.image_step(),
                    Some(ImageStep::Generate | ImageStep::Edit)
                ) || call.web_step().is_some();
                let tiled = group.is_none()
                    && !card
                    && !call.is_milestone()
                    && call.panel().is_none()
                    && call.connector().is_none();
                let loading =
                    tiled && (call.state == ToolState::Running || live) && !cx.reduce_motion();
                div()
                    .relative()
                    .w_full()
                    .when(group.is_some(), |d| {
                        d.pl(px(crate::activity::TILE_RAIL_INDENT))
                            .child(crate::activity::tile_rail(tail))
                    })
                    // A lone step leads with a tile like a group's, coloured by
                    // the kind of work; while it runs, its spinner sits there.
                    .when(tiled, |d| {
                        let tile = crate::tab_tile::ACTIVITY_TILE;
                        let lead = if loading {
                            crate::tab_tile::mark_tile(
                                &tile,
                                crate::tab_tile::Face::Neutral,
                                crate::session_mark::spinner(
                                    ("tool-loader", message_start),
                                    crate::pulse::Rate::Half,
                                ),
                            )
                        } else {
                            let glyph =
                                crate::activity::summary(std::slice::from_ref(&*call), false).1;
                            let (face, mark, _) = crate::tab_tile::activity_face(glyph);
                            crate::tab_tile::mark_tile(&tile, face, mark)
                        };
                        d.flex().items_start().gap(px(8.)).child(
                            div()
                                .h(px(28.))
                                .flex_shrink_0()
                                .opacity(step_opacity)
                                .flex()
                                .items_center()
                                .child(lead),
                        )
                    })
                    .child(
                        div()
                            .when(tiled, |d| d.min_w_0().flex_1())
                            .opacity(step_opacity)
                            .child(if let Some(summary) = web_group {
                                self.web_group_card(summary, message_start, cx)
                            } else {
                                self.tool(call, message_start, tiled, cx)
                            }),
                    )
                    .into_any_element()
            }
            Body::Reasoning => {
                let summary = self.messages[row.message]
                    .parser
                    .tree()
                    .blocks
                    .iter()
                    .flat_map(|block| markdown::rows(&block.block))
                    .map(|row| markdown::row_text(&row))
                    .find(|text| !text.trim().is_empty())
                    .unwrap_or_else(|| "Thinking…".into())
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let open = self.expanded.contains(&message_start);
                div()
                    .id(("thinking", message_start))
                    .debug_selector(move || format!("thinking-{message_start}"))
                    .role(Role::Button)
                    .aria_label(format!(
                        "{} thinking: {summary}",
                        if open { "Hide" } else { "Show" }
                    ))
                    .aria_expanded(open)
                    .group("thinking-row")
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .focus_visible(|s| s.shadow(vec![crate::primitives::focus_ring_shadow()]))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py_1()
                    .px(px(6.))
                    .mx(px(-6.))
                    .rounded(px(6.))
                    .line_height(px(20.))
                    .text_size(px(13.5))
                    .text_color(content(0.68))
                    .hover(|s| s.bg(content(0.06)).text_color(content(0.9)))
                    .when(!nested_phase, |d| {
                        d.child(
                            icon("ai-idea", 14.)
                                .text_color(content(0.55))
                                .group_hover("thinking-row", |s| s.text_color(content(0.7))),
                        )
                    })
                    .child(div().min_w_0().flex_1().truncate().child(if open {
                        "Thinking".into()
                    } else {
                        summary
                    }))
                    .when(open, |d| {
                        d.child(
                            icon("chevron-down", 13.)
                                .text_color(content(0.55))
                                .flex_shrink_0(),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle(message_start, cx)))
                    .into_any_element()
            }
            Body::Markdown(ref md) => {
                let prepared = self.markdown_cache.get(row.key, md);
                let md = &prepared.row;
                let body = if let Part::Code { fence, lines } = &md.part {
                    self.code(fence.clone(), lines.clone(), ix, cx)
                } else if let Part::Visual { id, caption } = &md.part {
                    self.placed_visual(id, caption, cx)
                } else {
                    markdown::body_selected_scaled(
                        md,
                        format!("md-{ix}").into(),
                        if reasoning {
                            markdown::Tone::Reasoning
                        } else if row.work {
                            markdown::Tone::Work
                        } else if card_prose {
                            markdown::Tone::Reply
                        } else {
                            markdown::Tone::Normal
                        },
                        self.reveals.get(&message_start).map(|r| &r.fades),
                        self.frame_now,
                        if reasoning {
                            None
                        } else {
                            self.text_selection(row.key, message_start, !user && !error, cx)
                        },
                        Some(&prepared),
                        self.text_scale,
                    )
                    .into_any_element()
                };
                let prose = div()
                    .when(self.bot, |d| {
                        let key = row.key;
                        d.debug_selector(move || format!("bot-prose-{}-{}", key.0, key.1))
                    })
                    .w_full()
                    .flex()
                    .pt(px(if card_prose {
                        if card_first { 0. } else { md.gap }
                    } else if first_prose {
                        if after_receipt || row.work { 4. } else { 12. }
                    } else if row.work {
                        md.gap.min(12.)
                    } else {
                        md.gap
                    }))
                    .pl(px(md.indent.saturating_sub(1) as f32 * 24.))
                    .when(md.quote > 0, |d| {
                        d.ml(px(4.)).pl_4().border_l_4().border_color(content(0.2))
                    })
                    .when(md.indent > 0, |d| {
                        d.child(
                            div()
                                .w(px(24.))
                                .flex_shrink_0()
                                .text_color(content(0.78))
                                .child(md.marker.clone().unwrap_or_default()),
                        )
                    })
                    .child(body);
                if card_prose {
                    // The assistant's reply bubble: a borderless 18px-radius
                    // graphite card bleeding 14px into the column padding, with
                    // 14px of vertical breathing room on its outer ends.
                    // Contiguous rows stack into one continuous bubble.
                    div()
                        .relative()
                        .mx(px(-14.))
                        .px(px(14.))
                        .bg(assistant_card_fill())
                        .when(card_first, |d| d.rounded_t(px(18.)).pt(px(14.)))
                        .when(card_last, |d| d.rounded_b(px(18.)).pb(px(14.)))
                        .child(prose)
                        .into_any_element()
                } else {
                    prose.into_any_element()
                }
            }
            Body::Plain(text)
                if user
                    && self.bot
                    && first
                    && last
                    && attachments.is_empty()
                    && is_emoji_only(&text) =>
            {
                // In a Bot's chat a few emoji stand alone: no bubble or actions.
                div()
                    .relative()
                    .text_size(px(60.))
                    .line_height(px(60.))
                    .child(text.trim().to_owned())
                    .children(self.reaction_badge(message_start))
                    .into_any_element()
            }
            Body::Plain(text) => {
                let burst = self.burst.filter(|burst| {
                    user && first && burst.prompt == message_start && burst.active(self.frame_now)
                });
                let now = self.frame_now;
                // UserLinkPreview: the prompt's first link, drawn in its chunk.
                let message_link = self.messages[row.message].user_link.clone();
                let link = message_link
                    .as_ref()
                    .filter(|(chunk, _)| user && *chunk + 16 == row.key.1)
                    .map(|(_, link)| link.clone());
                let collapsed = !self.expanded_prompts.contains(&message_start);
                let clamp = user && first && collapsed && message_link.is_none();
                // Images sent on their own need no bubble beneath them.
                let bare = photo_body.is_some() && text.is_empty() && attachment_body.is_none();
                // The bubble's text scales with the chat; measurement shapes
                // the same size (see `prompt_lines`).
                let text_scale = self.text_scale;
                // `overflows`: hidden chunks, or more than four wrapped lines.
                // React never clamps a message that shows a link preview.
                let overflows = user
                    && message_link.is_none()
                    && last
                    && (!first
                        || self.clamped_prompts.contains(&message_start)
                        || self.prompt_lines(&text, window) > 4);
                let bubble_fill = self.bubble_fill();
                let bubble_ink = self.bubble_ink();
                let bubble = div()
                    .when(photo_body.is_none(), |d| d.w_full())
                    .relative()
                    .max_w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .text_color(if error {
                        rgb(0xf87171).into()
                    } else if user {
                        // The bubble is the Bot's identity surface in a Bot
                        // chat, or the theme accent otherwise.
                        bubble_ink
                    } else {
                        content(1.)
                    })
                    .when(user && !bare, |d| {
                        // AgentTranscript.tsx: text-sm (14px / 20px), px-3 py-2.
                        // Measurement shapes this font at the same size.
                        d.font(gpui::font(crate::fonts::UI))
                            .text_size(PROMPT_TEXT_SIZE * text_scale)
                            .line_height(px(20. * text_scale))
                            .px(PROMPT_PAD_X * 0.5)
                            .pt(px(if first { 8. } else { 0. }))
                            .pb(px(if last { 8. } else { 0. }))
                            .child(
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, _, window, cx| {
                                        // Match React's measured single-line bubble, including
                                        // when a window resize makes the same text wrap.
                                        let radius =
                                            if first && last && bounds.size.height <= px(37.) {
                                                f32::from(bounds.size.height) * 0.5
                                            } else {
                                                18.
                                            };
                                        let corners = gpui::Corners {
                                            top_left: px(if first { radius } else { 0. }),
                                            top_right: px(if first { radius } else { 0. }),
                                            bottom_left: px(if last { radius } else { 0. }),
                                            bottom_right: px(if last { radius } else { 0. }),
                                        };
                                        window.paint_quad(
                                            gpui::fill(bounds, bubble_fill).corner_radii(corners),
                                        );
                                        if let Some(burst) = burst.filter(burst::Burst::behind_text)
                                        {
                                            burst.paint(bounds, corners, now, window, cx);
                                        }
                                    },
                                )
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full(),
                            )
                    })
                    .children(
                        attachment_body
                            .map(|body| div().when(!text.is_empty(), |d| d.mb_2()).child(body)),
                    )
                    .when(!text.is_empty(), |d| {
                        // A commit pill's message leads with that action's icon.
                        let action_icon = (user && first && last)
                            .then(|| {
                                crate::conversation::git_actions::GitAction::message_icon(&text)
                            })
                            .flatten();
                        d.when_some(action_icon, |d, path| {
                            d.flex_row()
                                .items_center()
                                .gap(px(6.))
                                .child(icon(path, 14.).flex_shrink_0().text_color(content(0.6)))
                        })
                        .when_some(link.clone(), |d, link| {
                            d.child(self.user_link_text(&text, &link, row.key, message_start, cx))
                        })
                        .when(link.is_none(), |d| {
                            d.child(
                                div()
                                    .when(clamp, |d| d.line_clamp(4).text_ellipsis())
                                    .child({
                                        let styled = gpui::StyledText::new(text.clone())
                                            .with_highlights(markdown::mark_styles(
                                                &text,
                                                vec![],
                                                self.search_match
                                                    .as_ref()
                                                    .map_or("", |(_, q)| q.as_str()),
                                                self.search_match.as_ref().is_some_and(
                                                    |(start, _)| *start == message_start,
                                                ),
                                            ));
                                        let layout = styled.layout().clone();
                                        let child = styled.into_any_element();
                                        if let Some(selection) =
                                            self.text_selection(row.key, message_start, false, cx)
                                        {
                                            selection.wrap(text.clone(), layout, child)
                                        } else {
                                            child
                                        }
                                    }),
                            )
                        })
                    })
                    .children(burst.filter(|burst| !burst.behind_text()).map(|burst| {
                        let now = self.frame_now;
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, cx| {
                                // The same corners the bubble's fill paints.
                                let radius = if last && bounds.size.height <= px(37.) {
                                    f32::from(bounds.size.height) * 0.5
                                } else {
                                    18.
                                };
                                let bottom = px(if last { radius } else { 0. });
                                let corners = gpui::Corners {
                                    top_left: px(radius),
                                    top_right: px(radius),
                                    bottom_left: bottom,
                                    bottom_right: bottom,
                                };
                                burst.paint(bounds, corners, now, window, cx);
                            },
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                    }))
                    .when(overflows, |d| {
                        d.child(
                            div().flex().child(
                                div()
                                    .id(("prompt-more", message_start))
                                    .role(Role::Button)
                                    .aria_expanded(!collapsed)
                                    .aria_label(if collapsed { "Show more" } else { "Show less" })
                                    .focusable()
                                    .tab_stop(true)
                                    .focus_visible(|s| {
                                        s.shadow(vec![crate::primitives::focus_ring_shadow()])
                                    })
                                    .cursor_pointer()
                                    .mt_1()
                                    .px(px(7.))
                                    .py(px(3.))
                                    .rounded(px(7.))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(content(0.72))
                                    .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                                    .child(
                                        icon(
                                            if collapsed {
                                                "chevron-down"
                                            } else {
                                                "chevron-up"
                                            },
                                            12.,
                                        )
                                        .text_color(content(0.58)),
                                    )
                                    .child(if collapsed { "Show more" } else { "Show less" })
                                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_prompt(message_start, cx)
                                    })),
                            ),
                        )
                    })
                    .when(user && self.bot && first, |d| {
                        d.children(self.reaction_badge(message_start))
                    })
                    .when(
                        user && last
                            && !stacked
                            && (self.hovered_prompt == Some(message_start)
                                || self.hovered_prompt_actions == Some(message_start)
                                || (self.bot && self.controls_keep_open(message_start))),
                        |d| d.child(self.prompt_actions(message_start, cx)),
                    );
                match photo_body {
                    // Photos and their bubble enter as one message.
                    Some(photos) => div()
                        .w_full()
                        .min_w_0()
                        .max_w_full()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap_1()
                        .child(photos)
                        .child(bubble)
                        .into_any_element(),
                    None => bubble.into_any_element(),
                }
            }
        };
        let body = if let Some((_, tail)) = row.thought_phase {
            div()
                .relative()
                .w_full()
                .pl(px(crate::activity::TILE_RAIL_INDENT))
                .when(!tail || thought_header, |d| {
                    d.child(crate::activity::tile_rail_branch(tail, thought_header))
                })
                .child(body)
                .into_any_element()
        } else {
            body
        };
        let eligible_message = !self.document
            && !self.inline_activity
            && matches!(message_role.as_str(), "user" | "assistant");
        // Only the message's own prose/prompt carries its decorations. Work
        // lines, phases, tools, reasoning, progress and activity rows never do:
        // a hidden assistant comment whose only row is its WorkLine header must
        // not invent a second reaction/pin pair under that header.
        let message_content = match message_role.as_str() {
            "user" => matches!(self.rows[ix].body, Body::Plain(_)),
            "assistant" => matches!(self.rows[ix].body, Body::Markdown(_)),
            _ => false,
        };
        let pinned = eligible_message && self.chat_meta.is_pinned(message_start);
        let highlighted = eligible_message
            && self
                .highlighted_message()
                .is_some_and(|start| start == message_start);
        let decorations_owner = eligible_message && last && message_content;
        let body = if decorations_owner {
            match self.message_decorations(message_start, user, cx) {
                Some(decorations) => div()
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .when(user, |d| d.items_end())
                    .child(body)
                    .child(decorations)
                    .into_any_element(),
                None => body,
            }
        } else {
            body
        };
        let key = row.key;
        let receipt = matches!(self.rows[ix].body, Body::WorkLine { .. });
        let inside_tools = row.thought_phase.is_some_and(|(_, tail)| !tail || !last)
            || matches!(
                self.rows[ix].body,
                Body::Tool {
                    group: Some(_),
                    tail: false,
                    ..
                }
            );
        // Unfolded work that opens with a tool group: the header's tile
        // connects down into that group's tile.
        let leads_into_group = !self.fold_work
            && matches!(self.rows[ix].body, Body::WorkLine { .. })
            && matches!(
                self.rows.get(ix + 1).map(|r| &r.body),
                Some(Body::Phase { .. })
            );
        let receipt_open = match self.rows[ix].body {
            // Only folding work hangs it from the header on a rail.
            Body::WorkLine { turn, .. } if self.fold_work => {
                self.work_folds.get(&turn).copied().unwrap_or(false)
            }
            _ => leads_into_group,
        };
        // The other end of that connector: from the row's top into the tile.
        let joined_to_header = !self.fold_work
            && matches!(self.rows[ix].body, Body::Phase { .. })
            && ix > 0
            && matches!(self.rows[ix - 1].body, Body::WorkLine { .. });
        let prose = matches!(self.rows[ix].body, Body::Markdown(..));
        let rail_branch = matches!(self.rows[ix].body, Body::Phase { .. })
            || (!nested_phase && (thought_header || (prose && first_prose)))
            || matches!(
                self.rows[ix].body,
                Body::Tool { group: None, .. } | Body::Connector(_)
            );
        // Keep a phase header the same height whether its body is present or
        // leaving. The last tool carries the group's animated bottom padding.
        let card = matches!(self.rows[ix].body, Body::BotCard(_));
        let (card_top, card_bottom) = if card && self.bot {
            self.bot_card_spacing(ix)
        } else if self
            .rows
            .get(ix + 1)
            .is_some_and(|r| matches!(r.body, Body::BotCard(_) | Body::Launch(_)))
        {
            (4., 8.)
        } else {
            (4., 12.)
        };
        let (surface_top, surface_bottom) = match seat {
            Some(activity_row::Seat::Surface { first, last }) => (
                Some(if first { 6. } else { 0. }),
                Some(if last { 10. } else { 0. }),
            ),
            _ => (None, None),
        };
        let bottom = if card {
            card_bottom
        } else if let Some(bottom) = surface_bottom {
            bottom
        } else if inside_tools || matches!(self.rows[ix].body, Body::Phase { .. }) {
            0.
        } else if receipt || (last && is_tool) {
            4.
        } else if last {
            // A prompt sits between two turns: match the room above it, so it
            // doesn't read as part of the reply below.
            8.
        } else {
            0.
        };
        let natural = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .when(pinned, |d| d.rounded(px(10.)).bg(content(0.03)))
            .when(highlighted, |d| d.rounded(px(10.)).bg(content(0.06)))
            .when(eligible_message, |d| {
                let menu_start = message_start;
                let selector = format!("message-row-{message_start}");
                d.when(first, |d| d.debug_selector(move || selector.clone()))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            this.open_message_menu(menu_start, event.position, window, cx)
                        }),
                    )
            })
            .children(if first {
                self.unread_separator(message_start)
            } else {
                None
            })
            .children(if first {
                self.bot_separator(message_start)
            } else {
                None
            })
            .children(if first {
                self.day_separator(message_start)
            } else {
                None
            })
            .children(if first {
                self.provider_separator(message_start)
            } else {
                None
            })
            .child(
                div()
                    .id(("row", ix))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(COLUMN))
                            .min_w_0()
                            .px(px(COLUMN_PAD))
                            .pt(px(if card && self.bot {
                                card_top
                            } else if let Some(top) = surface_top {
                                top
                            } else if first && !is_tool && !prose {
                                if user {
                                    4.
                                } else if receipt && !self.bot {
                                    12.
                                } else {
                                    0.
                                }
                            } else {
                                0.
                            }))
                            .pb(px(if row.work {
                                0.
                            } else if self.bot && user {
                                // `pt-1 pb-5`, or `pb-0` when the next message stacks on it.
                                if last && !stacked { 20. } else { 0. }
                            } else if self.bot && receipt {
                                0.
                            } else {
                                bottom
                            }))
                            .text_size(px(14.))
                            .line_height(px(24.))
                            .when(user && self.chat_layout, |d| {
                                d.pl(px(56.)).flex().justify_end()
                            })
                            .when(user && self.bot, |d| d.pr(px(COLUMN_PAD)))
                            .child(
                                div()
                                    .relative()
                                    .min_w_0()
                                    .when(user && self.chat_layout, |d| d.max_w(PROMPT_BUBBLE_MAX))
                                    .when_some(prompt_width, |d, width| d.w(width))
                                    .when(user && !self.chat_layout, |d| d.w_full())
                                    .when(!user, |d| d.w_full())
                                    .when(row.work, |d| {
                                        d.pl(px(crate::activity::TILE_RAIL_INDENT))
                                            .pb(px(bottom))
                                            .when(!nested_phase || !row.work_tail, |d| {
                                                d.child(crate::activity::tile_rail_branch(
                                                    row.work_tail,
                                                    rail_branch,
                                                ))
                                            })
                                    })
                                    .when(receipt_open, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                // From under the header's tile,
                                                // down its centre.
                                                .left(px(crate::activity::TILE_RAIL_X))
                                                .top(px(4. + crate::tab_tile::ACTIVITY_TILE.h))
                                                .bottom(px(-4.))
                                                .w(px(1.))
                                                .bg(crate::theme::rail_color()),
                                        )
                                    })
                                    .when(joined_to_header, |d| {
                                        // A tool group's tile sits 5px into its
                                        // row; the line meets it there.
                                        d.child(
                                            div()
                                                .absolute()
                                                .left(px(crate::activity::TILE_RAIL_X))
                                                .top_0()
                                                .h(px(5.))
                                                .w(px(1.))
                                                .bg(crate::theme::rail_color()),
                                        )
                                    })
                                    .child(body),
                            ),
                    ),
            );
        let outer = div()
            .id(gpui::SharedString::from(format!(
                "motion-{}-{}",
                key.0, key.1
            )))
            .w_full()
            .flex()
            .flex_col();
        let mut opacity = 1.;
        let mut translate_y = 0.;
        let motion = self
            .motions
            .get(&key)
            .filter(|_| animate)
            .filter(|m| m.group.is_none_or(|group| !self.windowed_phase(group)))
            .map(|m| (m.value(self.frame_now), m.step));
        if let Some(((_, fade), step)) = motion {
            opacity = if step { 1. } else { fade };
        }
        if let Some((prompt, born)) = self.prompt_rise
            && message_start >= prompt
            && !cx.reduce_motion()
        {
            let elapsed = born.elapsed().as_secs_f32();
            if message_start == prompt {
                let rise = crate::reveal::bezier((elapsed / 0.56).min(1.), 0.22, 1., 0.36, 1.);
                let fade = crate::reveal::bezier((elapsed / 0.48).min(1.), 0., 0., 0.58, 1.);
                translate_y =
                    (f32::from(self.viewport.size.height) * 0.3 - TOP_INSET).max(0.) * (1. - rise);
                opacity *= fade;
            } else {
                let t = ((elapsed - 0.56) / 0.32).clamp(0., 1.);
                let reveal = crate::reveal::bezier(t, 0.22, 1., 0.36, 1.);
                translate_y = 10. * (1. - reveal);
                opacity *= reveal;
            }
        }
        if matches!(self.rows[ix].body, Body::Plain(_) | Body::Markdown(_))
            && let Some(born) = self.entrances.get(&message_start)
            && !cx.reduce_motion()
        {
            // The identity line and footer persist while only the message body
            // enters, matching React's data-chat-message boundary.
            // useBottomChatMotion's entrance: a sent message rises 16px over
            // 360ms, a reply 10px over 280ms.
            let (rise, duration) = if user { (16., 0.36) } else { (10., 0.28) };
            let t = crate::reveal::bezier(
                (born.elapsed().as_secs_f32() / duration).min(1.),
                0.22,
                1.,
                0.36,
                1.,
            );
            translate_y += rise * (1. - t);
            opacity *= t;
        }
        // ListState positions the layout root itself. Translate its child so
        // the motion survives prepaint_as_root without affecting row height.
        let natural = natural.relative().top(px(translate_y));
        let body = if let Some(((mut height, _), _)) = motion {
            if let Some(group) = self.motions[&key].group {
                height = self.phase_layouts[&group].row_progress(key, height);
            }
            Disclosure::new(natural, self.viewport.size.width, height).into_any_element()
        } else {
            natural.into_any_element()
        };
        outer
            .when(motion.is_some(), |d| d.overflow_hidden())
            .when(
                self.bot
                    || user
                    || (!self.document && !self.inline_activity && message_role == "assistant"),
                |d| {
                    d.on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        this.bot_hover(user, message_start, message_turn, key, *hovered, cx)
                    }))
                },
            )
            .opacity(opacity)
            .child(body)
            .into_any_element()
    }

    fn anchor_row(&self) -> Option<usize> {
        self.anchor_turn.and_then(|prompt| {
            if prompt == SAVED_DRAFT_START {
                self.rows
                    .iter()
                    .position(|row| matches!(row.body, Body::SavedDraft))
            } else {
                self.messages
                    .binary_search_by_key(&prompt, |m| m.start)
                    .ok()
                    .map(|message| self.messages[message].display_start)
            }
        })
    }
    // Only measure enough of the live turn to fill the viewport. Older history
    // stays virtualized, and a long reply needs no additional blank space.
    fn footer_height(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Pixels {
        if self.inline_activity {
            return px(8.);
        }
        let mut remaining = 0.;
        if let Some(first) = self.anchor_row() {
            remaining = (f32::from(self.viewport.size.height) - TOP_INSET - BOTTOM_INSET).max(0.);
            for ix in first..self.rows.len() {
                if remaining <= 0. {
                    break;
                }
                remaining -= f32::from(self.measure_row_height(ix, window, cx));
            }
        }
        px(BOTTOM_INSET + remaining.max(0.))
    }
    fn footer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .h(self.footer_height(window, cx))
            .w_full()
            .into_any_element()
    }
    fn update_jump(&mut self, cx: &mut Context<Self>) {
        let show = !self.embedded
            && !self.list.is_following_tail()
            && self.list.max_offset_for_scrollbar().y > px(1.);
        if self.show_jump != show {
            self.show_jump = show;
            cx.notify();
        }
    }
    pub(crate) fn set_jump_beside_pill(&mut self, beside: bool, cx: &mut Context<Self>) {
        if self.jump_beside_pill != beside {
            self.jump_beside_pill = beside;
            cx.notify();
        }
    }
    pub(crate) fn jump_bounds(&self) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.show_jump.then(|| self.jump_anchor.get()).flatten()
    }
    fn jump_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.follow = Follow::default();
        self.list.set_follow_mode(FollowMode::Tail);
        self.list.scroll_to_end();
        self.show_jump = false;
        cx.notify();
    }
    fn toggle(&mut self, start: usize, cx: &mut Context<Self>) {
        if !self.expanded.remove(&start) {
            self.expanded.insert(start);
        }
        self.list.pause_following_tail();
        self.rebuild(start, cx);
    }
    /// Fades/slides a delegation card in once and gives a status change its
    /// own short transition. The card id keys both clocks so repainting or
    /// patching the same card never restarts its entrance.
    fn delegation_card_animation(
        &mut self,
        value: &serde_json::Value,
        now: Instant,
        reduce_motion: bool,
    ) -> crate::bots::cards::DelegationMotion {
        let id = value["id"].as_str().unwrap_or_default().to_owned();
        let status = format!(
            "{}:{}:{}",
            value["type"].as_str().unwrap_or("delegation"),
            value["status"].as_str().unwrap_or("sent"),
            value["isReply"].as_bool().unwrap_or(false),
        );
        let settled_at = now
            .checked_sub(std::time::Duration::from_secs(1))
            .unwrap_or(now);
        let state = self
            .delegation_motions
            .entry(id)
            .or_insert_with(|| DelegationCardState {
                born: if reduce_motion { settled_at } else { now },
                status: status.clone(),
                status_born: None,
            });
        if state.status != status {
            state.status = status;
            state.status_born = (!reduce_motion).then_some(now);
        }
        if reduce_motion {
            state.born = settled_at;
            state.status_born = None;
            return crate::bots::cards::DelegationMotion::default();
        }
        let entered = state.entered_at(now);
        let status_t = state.status_at(now);
        crate::bots::cards::DelegationMotion {
            entered: crate::reveal::bezier(entered, 0.22, 1., 0.36, 1.),
            status: status_t.map(|t| crate::reveal::bezier(t, 0.2, 0.8, 0.2, 1.)),
            animating: state.animating_at(now),
        }
    }
    /// Expands or re-clamps a long delegated message without re-animating or
    /// opening the other Bot's chat.
    pub(crate) fn toggle_delegation_text(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.expanded_delegations.remove(id) {
            self.expanded_delegations.insert(id.to_string());
        }
        if let Some(ix) = self.rows.iter().position(|row| {
            matches!(&row.body, Body::BotCard(value)
                if value["id"].as_str() == Some(id)
                    && matches!(value["type"].as_str(), Some("delegation" | "delegation-reply")))
        }) {
            self.list.remeasure_items(ix..ix + 1);
        }
        cx.notify();
    }
    /// "Show more" opens a message in place, without a transition.
    fn toggle_prompt(&mut self, start: usize, cx: &mut Context<Self>) {
        if !self.expanded_prompts.remove(&start) {
            self.expanded_prompts.insert(start);
        }
        self.list.pause_following_tail();
        self.rebuild(start, cx);
    }
    /// Wrapped lines of a user message's text at the bubble's text width.
    fn prompt_lines(&self, text: &str, window: &Window) -> usize {
        let column = self.viewport.size.width.min(px(COLUMN));
        // Row padding (`pl-14` and `COLUMN_PAD` in the chat layout,
        // `COLUMN_PAD` both sides otherwise), the bubble's 36rem cap and its
        // `px-3`.
        let bubble = if self.chat_layout {
            (column - px(56. + COLUMN_PAD)).min(PROMPT_BUBBLE_MAX)
        } else {
            column - px(2. * COLUMN_PAD)
        };
        let text = SharedString::from(text.trim_end().to_owned());
        measurements::shape_prompt(text, Some(bubble - PROMPT_PAD_X), window, self.text_scale)
            .map(|line| line.wrap_boundaries.len() + 1)
            .sum()
    }
    /// Whether a phase nobody has opened or closed shows its steps. Routine
    /// work stays a one-line summary, even while it runs, unless the reader
    /// asked for live steps or already opened the Bot activity it is in.
    fn phase_opens(&self, active: bool) -> bool {
        self.inline_activity || (active && self.live_steps)
    }
    fn toggle_phase(&mut self, group: usize, open: bool, cx: &mut Context<Self>) {
        self.phase_toggle = Some(group);
        self.phases.insert(group, open);
        self.list.pause_following_tail();
        self.rebuild(group, cx);
    }
}
impl gpui::EventEmitter<ResponseRequest> for TranscriptView {}
impl Render for TranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        gpui::frame_stats::count("render:transcript");
        self.perf_scroll(window, cx);
        let top = self.list.logical_scroll_top();
        // Rows that don't fill the viewport can't scroll, so their top being
        // on screen asks for older turns too. Layout must have run first.
        let short = top.item_ix == 0
            && top.offset_in_item <= px(0.)
            && !self.history_failed
            && (self.history_start > 0 || self.history_before.is_some())
            && self.list.bounds_for_item(0).is_some();
        if (std::mem::take(&mut self.history_requested)
            && !self.list.is_following_tail()
            && top.item_ix <= 2)
            || short
        {
            self.load_older_history(cx);
        }
        if self.selection_focus.is_none() {
            self.selection_focus = Some(cx.focus_handle());
        }
        self.selection.begin_frame();
        self.phase_max_height = live_phase::max_height(window);
        self.frame_now = Instant::now();
        for reveal in self.reveals.values_mut() {
            reveal.fades.advance(self.frame_now);
        }
        self.markdown_cache
            .begin_frame(&self.file_link_base, &self.search_match);
        self.begin_measurements(window, cx);
        if !self.scroll_bound {
            self.scroll_bound = true;
            self.list
                // The list holds its state borrow while delivering the event.
                // Read the final scroll geometry in our trailing layout probe.
                .set_scroll_handler(cx.listener(|this, _, _, cx| {
                    this.selection.clear();
                    this.history_requested =
                        this.history_start > 0 || this.history_before.is_some();
                    cx.notify()
                }));
        }
        self.update_follow(window, cx);
        let now = Instant::now();
        if self.prompt_rise_pending {
            self.prompt_rise_pending = false;
            if let Some((_, born)) = self.prompt_rise.as_mut() {
                *born = now;
            }
        }
        self.rendered = 0;
        self.render_passes += 1;
        let view = cx.entity().downgrade();
        let after = cx.entity().downgrade();
        div()
            .id("transcript")
            .key_context("TranscriptSelection")
            .track_focus(self.selection_focus.as_ref().unwrap())
            .on_action(cx.listener(Self::copy_selection))
            .on_action(cx.listener(Self::open_link_menu))
            .capture_any_mouse_down(cx.listener(
                |this, event: &gpui::MouseDownEvent, window, cx| {
                    if event.button == gpui::MouseButton::Right && this.links.open.is_none() {
                        window.focus(this.selection_focus.as_ref().unwrap(), cx);
                    }
                },
            ))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.selection.clear_if_not_dragging();
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.selection.active() {
                    this.selection.clear();
                    cx.notify();
                    cx.stop_propagation()
                }
            }))
            .on_mouse_move(cx.listener(Self::move_selection))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(Self::finish_selection))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(Self::finish_selection))
            .role(Role::Log)
            .aria_label(if self.inline_activity {
                "Bot activity"
            } else if self.document {
                "Note body"
            } else {
                "Conversation transcript"
            })
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let _ = view.update(cx, |this, cx| {
                            if this.viewport != bounds {
                                // Layout learns the width after the outline
                                // was built. Redraw after this frame only if
                                // its visibility changes; an extra layout
                                // otherwise advances chat motion needlessly.
                                if this.outline_visible_at(this.viewport.size.width)
                                    != this.outline_visible_at(bounds.size.width)
                                {
                                    let view = cx.entity();
                                    cx.defer(move |cx| view.update(cx, |_, cx| cx.notify()));
                                }
                                this.selection.clear();
                                this.viewport = bounds;
                                this.list
                                    .remeasure_items(this.footer_ix()..this.footer_ix() + 1);
                            }
                            let resized = this.update_follow_viewport(bounds, window);
                            // Refresh the row-height baseline after a real resize even
                            // when the chat is idle, ready for the next send.
                            this.schedule_frame(resized, window, cx);
                        });
                    },
                    |bounds, _, window, _| paint_edge_fade(bounds, true, window),
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .child(
                list(
                    self.list.clone(),
                    cx.processor(|this, ix: usize, window, cx| {
                        if ix == this.footer_ix() {
                            this.footer(window, cx)
                        } else {
                            let row = this.row(ix, window, cx);
                            this.reflow.wrap(this.rows[ix].key, row, this.follow.offset)
                        }
                    }),
                )
                .pt(px(if self.inline_activity { 0. } else { TOP_INSET }))
                .size_full(),
            )
            .when(self.history_loading, |d| {
                // Older pages breathe in as skeletons at the top edge while
                // they load; the shared clock holds them still under reduced
                // motion, and the bars never take the pointer.
                d.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .debug_selector(|| "history-skeletons".into())
                                .w_full()
                                .max_w(px(COLUMN))
                                .px(px(COLUMN_PAD))
                                .pt(px(TOP_INSET))
                                .flex()
                                .flex_col()
                                .gap(px(crate::tokens::space::MD))
                                .child(crate::primitives::skeleton("history-skeleton-a", 320., 12.))
                                .child(crate::primitives::skeleton("history-skeleton-b", 240., 12.))
                                .child(crate::primitives::skeleton(
                                    "history-skeleton-c",
                                    280.,
                                    12.,
                                )),
                        ),
                )
            })
            .child(
                canvas(
                    move |_, _, cx| {
                        let _ = after.update(cx, |this, cx| {
                            this.update_jump(cx);
                            this.update_outline(cx);
                        });
                    },
                    |bounds, _, window, _| paint_edge_fade(bounds, false, window),
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .children(self.outline(window, cx))
            .children(self.selection_menu(cx))
            .child(self.link_overlays(cx))
            .child(self.chat_overlays(cx))
            .children(self.work_item_card(window, cx))
            .when(self.show_jump, |d| {
                // Centered, or the column's right end when the commit pill
                // takes the left.
                let beside_pill = self.jump_beside_pill;
                d.child(
                    div()
                        .absolute()
                        .bottom(px(8.))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .w_full()
                                .max_w(px(crate::theme::COLUMN))
                                .px(px(COLUMN_PAD))
                                .flex()
                                .map(|d| {
                                    if beside_pill {
                                        d.justify_end()
                                    } else {
                                        d.justify_center()
                                    }
                                })
                                .child(
                                    div()
                                        .id("jump-to-bottom")
                                        .child(self.jump_anchor.probe())
                                        .role(Role::Button)
                                        .aria_label("Scroll to bottom")
                                        .relative()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .size(px(30.))
                                        .rounded_full()
                                        .border_1()
                                        .border_color(content(0.1))
                                        .text_color(content(0.7))
                                        .hover(|s| s.text_color(content(1.)).bg(content(0.04)))
                                        .child(floating_surface())
                                        .child(icon("chevron-down", 16.))
                                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.jump_to_bottom(cx)),
                                        ),
                                ),
                        ),
                )
            })
    }
}

/// The frosted fill behind the round controls floating over the transcript.
pub(crate) fn floating_surface() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |bounds, _, window, _| {
            let radius = bounds.size.height / 2.;
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            window.paint_quad(
                gpui::fill(bounds, content(0.04))
                    .corner_radii(radius)
                    .border_color(gpui::backdrop_blur_marker(12. * window.scale_factor())),
            );
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            window.paint_quad(gpui::fill(bounds, rgb(CHAT)).corner_radii(radius));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

fn paint_edge_fade(bounds: Bounds<Pixels>, begin: bool, window: &mut Window) {
    #[cfg(target_os = "macos")]
    window.paint_quad(gpui::fill(bounds, gpui::black()).border_color(
        gpui_apple::metal_renderer::edge_fade_marker(
            begin,
            TOP_FADE * window.scale_factor(),
            BOTTOM_INSET * window.scale_factor(),
        ),
    ));
    // A color overlay cannot mask text without tinting the pane and creating
    // a seam above the composer. Only the Metal backend supports a real mask.
    #[cfg(not(target_os = "macos"))]
    let _ = (bounds, begin, window);
}

#[cfg(test)]
mod bot_status_tests {
    use super::*;

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }
    fn tool(name: &str, input: serde_json::Value) -> Row {
        let mut call = ToolCall::new("t", name);
        call.input = input.to_string();
        row("tool", &serde_json::to_string(&call).unwrap())
    }
    fn label(rows: Vec<Row>) -> String {
        bot_work_label(&rows, 0)
    }

    #[test]
    fn status_says_what_the_bot_is_doing() {
        let prompt = row("user", "Review the open PRs");
        assert_eq!(
            label(vec![
                prompt.clone(),
                row("reasoning", "**Finding the Native Code repo**\n\nLooking…")
            ]),
            "Finding the Native Code repo…"
        );
        // Raw thinking prose has no heading, so it stays generic.
        assert_eq!(
            label(vec![
                prompt.clone(),
                row("reasoning", "The user wants me to look at PRs.")
            ]),
            "Thinking…"
        );
        assert_eq!(
            label(vec![
                prompt.clone(),
                tool(
                    "Bash",
                    serde_json::json!({"command":"gh pr list","description":"List open PRs"})
                )
            ]),
            "List open PRs…"
        );
        assert_eq!(
            label(vec![
                prompt.clone(),
                tool(
                    "Bash",
                    serde_json::json!({"command":"gh pr list --state open"})
                )
            ]),
            "Looking at pull requests…"
        );
        assert_eq!(
            label(vec![
                prompt.clone(),
                tool(
                    "mcp__native_code_app__app",
                    serde_json::json!({"action":"memory.add","input":{"fact":"x"}})
                )
            ]),
            "Remembering that…"
        );
        assert_eq!(
            label(vec![
                prompt,
                tool(
                    "mcp__github__search_repositories",
                    serde_json::json!({"query":"native-code"})
                )
            ]),
            "GitHub · Searching repositories…"
        );
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::*;
    use gpui::{TestAppContext, WindowBounds, WindowOptions, point};

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }
    fn settle(view: &mut TranscriptView, cx: &mut Context<TranscriptView>) {
        for reveal in view.reveals.values_mut() {
            reveal.settle(Instant::now());
        }
        view.prompt_rise = None;
        view.motions.clear();
        view.rebuild(0, cx);
    }

    #[gpui::test]
    fn expanded_user_chunks_paint_one_aligned_bubble(cx: &mut TestAppContext) {
        // Compare settled bubble geometry rather than per-row resize glides.
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(1000.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| TranscriptView::new()),
            )
            .unwrap()
        });
        // Newline splitting produces three rows, with the widest text in the
        // middle. Check both natural-width and capped, wrapped messages.
        for (wide, width) in [
            ("a medium length line".to_owned(), 900.),
            ("wide text ".repeat(20), 900.),
            ("wide text ".repeat(20), 400.),
        ] {
            cx.simulate_window_resize(window.into(), size(px(width), px(1000.)));
            let mut transcript = native_code_core::transcript::Transcript::default();
            transcript.begin("user");
            transcript.append(&format!(
                "{}\n{wide}\n{}",
                "x\n".repeat(12),
                "y\n".repeat(12)
            ));
            assert!(transcript.rows.len() >= 3);
            window
                .update(cx, |view, _, cx| {
                    view.patch(0, transcript.rows, cx);
                    if !view.expanded_prompts.contains(&0) {
                        view.toggle_prompt(0, cx);
                    }
                    settle(view, cx);
                })
                .unwrap();
            // The viewport probe invalidates retained list heights after a
            // resize; draw again to inspect the resulting geometry.
            for _ in 0..2 {
                window.update(cx, |_, _, cx| cx.notify()).unwrap();
                cx.refresh().unwrap();
                cx.run_until_parked();
            }
            window
                .update(cx, |view, window, _| {
                    let mut bubbles: Vec<_> = window
                        .painted_quads()
                        .into_iter()
                        .filter(|quad| quad.background == user_bubble_fill().into())
                        .collect();
                    bubbles.sort_by(|a, b| a.bounds.top().0.total_cmp(&b.bounds.top().0));
                    assert_eq!(bubbles.len(), view.rows.len());
                    assert!(bubbles.len() >= 3);
                    let first = &bubbles[0];
                    let last = bubbles.last().unwrap();
                    assert!(first.corner_radii.top_left.0 > 0.);
                    assert!(last.corner_radii.bottom_left.0 > 0.);
                    for pair in bubbles.windows(2) {
                        let (a, b) = (&pair[0], &pair[1]);
                        assert_eq!(a.bounds.left(), b.bounds.left(), "shared left edge");
                        assert_eq!(a.bounds.size.width, b.bounds.size.width, "shared width");
                        assert_eq!(a.bounds.bottom(), b.bounds.top(), "no gaps between chunks");
                        assert_eq!(a.corner_radii.bottom_left.0, 0.);
                        assert_eq!(b.corner_radii.top_left.0, 0.);
                    }
                    assert!(first.bounds.size.width.0 / window.scale_factor() <= 576.);
                })
                .unwrap();
        }
        window
            .update(cx, |view, _, cx| {
                // A source patch updates rows in place; it does not truncate
                // the previous prompt's continuation rows.
                *view = TranscriptView::new();
                view.patch(0, vec![row("user", "Hi")], cx);
                settle(view, cx);
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |_, window, _| {
                let bubble = window
                    .painted_quads()
                    .into_iter()
                    .find(|quad| quad.background == user_bubble_fill().into())
                    .unwrap();
                assert!(
                    bubble.bounds.size.width.0 / window.scale_factor() < 96.,
                    "short messages still shrink to their text"
                );
                assert_eq!(
                    bubble.corner_radii.top_left.0 * 2.,
                    bubble.bounds.size.height.0
                );
                assert_eq!(
                    bubble.corner_radii.top_left,
                    bubble.corner_radii.bottom_left
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn assistant_prose_runs_wear_one_continuous_reply_card(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(1000.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| TranscriptView::new()),
            )
            .unwrap()
        });
        let mut transcript = native_code_core::transcript::Transcript::default();
        transcript.begin("user");
        transcript.append("Give me three points");
        transcript.begin("assistant");
        transcript.append("First point here.\n\nSecond point follows.\n\nThird point closes.");
        window
            .update(cx, |view, _, cx| {
                view.patch(0, transcript.rows, cx);
                settle(view, cx);
            })
            .unwrap();
        for _ in 0..2 {
            window.update(cx, |_, _, cx| cx.notify()).unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
        }
        window
            .update(cx, |_, window, _| {
                let mut cards: Vec<_> = window
                    .painted_quads()
                    .into_iter()
                    .filter(|quad| quad.background == assistant_card_fill().into())
                    .collect();
                cards.sort_by(|a, b| a.bounds.top().0.total_cmp(&b.bounds.top().0));
                assert!(
                    !cards.is_empty(),
                    "the assistant's prose wears the reply card"
                );
                let first = &cards[0];
                let last = cards.last().unwrap();
                assert!(first.corner_radii.top_left.0 > 0., "the run opens rounded");
                assert!(
                    last.corner_radii.bottom_left.0 > 0.,
                    "the run closes rounded"
                );
                for pair in cards.windows(2) {
                    let (a, b) = (&pair[0], &pair[1]);
                    assert_eq!(a.bounds.left(), b.bounds.left(), "shared left edge");
                    assert_eq!(a.bounds.size.width, b.bounds.size.width, "shared width");
                    assert_eq!(a.bounds.bottom(), b.bounds.top(), "no gaps between rows");
                    assert_eq!(a.corner_radii.bottom_left.0, 0., "middle rows stay square");
                    assert_eq!(b.corner_radii.top_left.0, 0., "middle rows stay square");
                }
            })
            .unwrap();
    }

    #[gpui::test]
    fn settled_tab_switches_preserve_rows_layout_and_scroll(cx: &mut TestAppContext) {
        let view = cx.new(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Question"),
                    row("assistant", "A settled **answer**."),
                ],
                cx,
            );
            settle(view, cx);
            view.list.pause_following_tail();
            view.list.scroll_to(ListOffset {
                item_ix: 1,
                offset_in_item: px(7.),
            });
            let position = view.list.logical_scroll_top();
            let rows = view.rows.as_ptr();
            let rebuilds = view.rebuild_passes;
            view.phase_layouts.insert(
                999,
                PhaseLayout {
                    width: px(600.),
                    height: 42.,
                    rows: HashMap::new(),
                },
            );
            for _ in 0..20 {
                view.visible(false, cx);
                view.animate_frame(cx);
                view.visible(true, cx);
            }
            assert_eq!(view.rebuild_passes, rebuilds);
            assert_eq!(view.rows.as_ptr(), rows);
            assert!(view.phase_layouts.contains_key(&999));
            let restored = view.list.logical_scroll_top();
            assert_eq!(restored.item_ix, position.item_ix);
            assert_eq!(restored.offset_in_item, position.offset_in_item);
            assert!(!view.list.is_following_tail());
        });
    }

    #[gpui::test]
    fn exit_rows_survive_a_patch_that_merges_messages(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(false));
        let window = cx.update(|cx| {
            cx.open_window(WindowOptions::default(), |_, cx| {
                cx.new(|_| TranscriptView::new())
            })
            .unwrap()
        });
        window
            .update(cx, |view, _, cx| {
                view.patch(
                    0,
                    vec![row("user", "Question"), row("assistant", "Answer")],
                    cx,
                );
                settle(view, cx);
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                // The second source row now continues the first message, so
                // the answer's row exits while only one message remains.
                assert!(view.rows.iter().any(|r| r.key.0 == 1));
                let mut continuation = row("assistant", " continued");
                continuation.first = false;
                view.patch(0, vec![row("assistant", "Answer"), continuation], cx);
                assert_eq!(view.messages.len(), 1);
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, _| {
                assert!(view.rows.iter().all(|r| r.message < view.messages.len()));
            })
            .unwrap();
    }

    #[gpui::test]
    fn hiding_settles_live_text_and_showing_reuses_hidden_updates(cx: &mut TestAppContext) {
        let view = cx.new(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.streaming = true;
            view.live_start = 1;
            view.patch(
                0,
                vec![
                    row("user", "Question"),
                    row("assistant", "The complete live answer has arrived."),
                ],
                cx,
            );
            // Reproduce a response still catching up to its received text.
            view.reveals.insert(
                1,
                PacedText::new(
                    "The complete live answer has arrived.",
                    true,
                    Instant::now(),
                ),
            );
            assert!(view.reveals[&1].behind());
            let before = view.rebuild_passes;
            view.visible(false, cx);
            assert_eq!(view.rebuild_passes, before + 1);
            assert!(!view.reveals[&1].behind());
            view.patch(1, vec![row("assistant", "Updated while hidden.")], cx);
            let updated = view.rebuild_passes;
            view.visible(true, cx);
            assert_eq!(view.rebuild_passes, updated);
            assert!(
                view.rows
                    .iter()
                    .any(|row| matches!(&row.body, Body::Markdown(md)
                if crate::markdown::selection_text(md).contains("Updated while hidden.")))
            );
        });
    }

    #[test]
    fn saved_work_line_uses_turn_provenance_and_never_invents_legacy_model_or_duration() {
        assert_eq!(
            work_title(Some("Saved Model"), Some(9500), false),
            "Saved Model worked for 10s"
        );
        assert_eq!(work_title(None, Some(60000), false), "Worked for 1m");
        assert_eq!(work_title(None, None, false), "Worked");
        assert_eq!(work_title(Some(""), None, false), "Worked");
        assert_eq!(
            work_title(Some("Saved Model"), Some(0), false),
            "Saved Model worked for 1s"
        );
        assert_eq!(
            work_title(Some("Live Model"), None, true),
            "Live Model working…"
        );
    }

    #[gpui::test]
    fn fresh_follow_ups_keep_provider_metrics_and_timing_on_the_original_turn(
        cx: &mut TestAppContext,
    ) {
        let view = cx.new(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.identity("codex", "Chosen Model");
            view.streaming(true, cx);
            view.patch(
                0,
                vec![row("user", "Prompt"), row("assistant", "Working")],
                cx,
            );
            view.record_provider_turn("provider-turn".into());
            view.patch(
                2,
                vec![row("user", "Also this"), row("assistant", "Done")],
                cx,
            );
            view.metrics(native_code_core::agent::TurnMetrics {
                output_tokens: 20,
                ..Default::default()
            });
            view.streaming(false, cx);
            assert_eq!(view.turns[&1].model, "Chosen Model");
            assert_eq!(
                view.turns[&1].provider_turn_id.as_deref(),
                Some("provider-turn")
            );
            assert_eq!(view.turns[&1].metrics.unwrap().output_tokens, 20);
            assert!(view.turns[&1].has_duration());
            assert!(view.turns[&1].completed_at.is_some());
            assert_eq!(view.turns[&3].model, "Chosen Model");
            assert!(
                !view.turns[&3].has_duration(),
                "a steer has provenance but no separate run duration"
            );
            assert!(view.turns[&3].metrics.is_none());
        });
    }

    #[test]
    fn phase_reveals_one_clipped_body_and_keeps_visible_steps_at_their_natural_height() {
        let layout = PhaseLayout {
            width: px(600.),
            height: 100.,
            rows: HashMap::from([
                ((1, 2), (0., 20.)),
                ((2, 2), (20., 50.)),
                ((3, 2), (70., 30.)),
            ]),
        };
        assert_eq!(layout.row_progress((1, 2), 0.5), 1.);
        assert_eq!(layout.row_progress((2, 2), 0.5), 0.6);
        assert_eq!(layout.row_progress((3, 2), 0.5), 0.);
        for progress in [0., 0.2, 0.5, 0.9, 1.] {
            let visible: f32 = layout
                .rows
                .iter()
                .map(|(key, (_, height))| height * layout.row_progress(*key, progress))
                .sum();
            assert!((visible - layout.height * progress).abs() < 0.001);
        }
    }

    #[gpui::test]
    fn clicking_a_phase_uses_one_reveal_and_rapid_toggles_preserve_its_progress(
        cx: &mut TestAppContext,
    ) {
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|_| TranscriptView::new())
            })
            .unwrap()
        });
        window
            .update(cx, |view, _, cx| {
                let tool = |id: &str| {
                    row(
                        "tool",
                        &serde_json::to_string(&ToolCall {
                            id: id.into(),
                            name: "Read".into(),
                            input: format!(r#"{{"file_path":"{id}.rs"}}"#),
                            output: "tool output".into(),
                            state: ToolState::Completed,
                            panel: None,
                            display: None,
                        })
                        .unwrap(),
                    )
                };
                view.patch(
                    0,
                    vec![
                        row("user", "Check"),
                        tool("one"),
                        tool("two"),
                        row("assistant", "Done"),
                    ],
                    cx,
                );
                view.work_folds.insert(1, true);
                view.rebuild(1, cx);
                view.motions.clear();
                view.toggle_phase(1, true, cx);
                let motions: Vec<_> = view
                    .rows
                    .iter()
                    .filter(|r| r.in_phase())
                    .map(|r| view.motions[&r.key].clone())
                    .collect();
                assert_eq!(motions.len(), 2, "the two compact steps share the body");
                for motion in &motions {
                    assert_eq!(motion.group, Some(1));
                    assert_eq!(motion.start, motions[0].start);
                    assert!(!motion.step);
                }
                view.toggle_phase(1, false, cx);
                assert!(
                    view.rows.iter().any(|r| r.in_phase()),
                    "closing retains the body through its exit"
                );
                assert!(
                    view.motions
                        .values()
                        .all(|m| m.group == Some(1) && !m.opening)
                );
                view.toggle_phase(1, true, cx);
                assert!(
                    view.motions
                        .values()
                        .all(|m| m.group == Some(1) && m.opening)
                );
                assert_eq!(view.phase_toggle, None);
                // Hold a partial reveal long enough to inspect actual list geometry.
                let start = Instant::now() - std::time::Duration::from_secs(25);
                for motion in view.motions.values_mut() {
                    *motion = Motion::phase(1, true, start);
                    motion.duration = std::time::Duration::from_secs(100);
                }
                view.visible = false;
                cx.notify();
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window.update(cx, |view, _, _| {
            let layout = &view.phase_layouts[&1];
            let steps: Vec<_> = view.rows.iter().enumerate().filter(|(_, r)| r.in_phase()).collect();
            let (first_ix, first) = steps.first().unwrap();
            let (last_ix, last) = steps.last().unwrap();
            let first_bounds = view.list.bounds_for_item(*first_ix).unwrap();
            let last_bounds = view.list.bounds_for_item(*last_ix).unwrap();
            assert!((f32::from(first_bounds.size.height) - layout.rows[&first.key].1).abs() < 0.1,
                "a revealed row must retain its natural height, rather than shrink with the group");
            assert!(f32::from(last_bounds.size.height) < layout.rows[&last.key].1,
                "the reveal clips the bottom of the body");
        }).unwrap();
    }

    #[gpui::test]
    fn closing_a_phase_keeps_its_header_and_final_frame_in_place(cx: &mut TestAppContext) {
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|_| TranscriptView::new())
            })
            .unwrap()
        });
        for width in [900., 320.] {
            cx.simulate_window_resize(window.into(), size(px(width), px(1400.)));
            window
                .update(cx, |view, _, cx| {
                    view.visible = false;
                    let mut source = vec![
                        row("user", "Check the collapse"),
                        row("assistant", "I will inspect the tools."),
                    ];
                    source.extend((0..5).map(|ix| {
                        row(
                            "tool",
                            &serde_json::to_string(&ToolCall {
                                id: ix.to_string(),
                                name: "Read".into(),
                                input: format!(r#"{{"file_path":"file-{ix}.rs"}}"#),
                                output: "A tool result that can wrap at a narrower width. "
                                    .repeat(3),
                                state: ToolState::Completed,
                                panel: None,
                                display: None,
                            })
                            .unwrap(),
                        )
                    }));
                    source.push(row("assistant", "The tools have finished."));
                    source.push(row("assistant", "Here is the final answer."));
                    view.patch(0, source, cx);
                    view.work_folds.insert(1, true);
                    view.phases.insert(2, true);
                    view.expanded.insert(3);
                    view.rebuild(0, cx);
                    view.list.pause_following_tail();
                    view.list.scroll_to(ListOffset {
                        item_ix: 0,
                        offset_in_item: px(0.),
                    });
                })
                .unwrap();
            cx.refresh().unwrap();
            let header = window
                .update(cx, |view, _, cx| {
                    assert_eq!(view.viewport.size.width, px(width));
                    let ix = view
                        .rows
                        .iter()
                        .position(|r| matches!(r.body, Body::Phase { group: 2, .. }))
                        .unwrap();
                    let header = view.list.bounds_for_item(ix).unwrap();
                    view.visible = true;
                    view.toggle_phase(2, false, cx);
                    view.visible = false;
                    header
                })
                .unwrap();
            cx.refresh().unwrap();
            let mut previous = window
                .update(cx, |view, _, _| {
                    let ix = view
                        .rows
                        .iter()
                        .position(|r| matches!(r.body, Body::Phase { group: 2, .. }))
                        .unwrap();
                    assert_eq!(
                        view.list.bounds_for_item(ix).unwrap(),
                        header,
                        "closing the body must not move or resize its header"
                    );
                    (0..view.rows.len())
                        .map(|ix| view.list.bounds_for_item(ix).unwrap())
                        .collect::<Vec<_>>()
                })
                .unwrap();
            for elapsed_ms in [40, 160, 220, 280, 310, 319, 320] {
                window
                    .update(cx, |view, _, cx| {
                        let start = Instant::now() - std::time::Duration::from_millis(elapsed_ms);
                        for motion in view.motions.values_mut() {
                            motion.start = start;
                        }
                        view.list.remeasure_items(0..view.rows.len() + 1);
                        cx.notify();
                    })
                    .unwrap();
                cx.refresh().unwrap();
                previous = window.update(cx, |view, _, _| {
                    let current: Vec<_> = (0..view.rows.len())
                        .map(|ix| view.list.bounds_for_item(ix).unwrap()).collect();
                    for (before, after) in previous.iter().zip(&current) {
                        assert!(after.top() <= before.top() + px(0.1),
                            "closing must not shift rows down at {elapsed_ms}ms: {before:?} vs {after:?}");
                    }
                    current
                }).unwrap();
            }
            let finishing = window
                .update(cx, |view, _, cx| {
                    let finishing: Vec<_> = view
                        .rows
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| !r.in_phase())
                        .map(|(ix, r)| (r.key, view.list.bounds_for_item(ix).unwrap()))
                        .collect();
                    // Hidden transcripts intentionally ignore queued frames.
                    // Drive this final visible frame explicitly for the test.
                    view.visible = true;
                    view.animate_frame(cx);
                    view.visible = false;
                    assert!(!view.rows.iter().any(|r| r.in_phase()));
                    finishing
                })
                .unwrap();
            cx.refresh().unwrap();
            window
                .update(cx, |view, _, _| {
                    for (key, before) in finishing {
                        let ix = view.rows.iter().position(|r| r.key == key).unwrap();
                        assert_eq!(
                            view.list.bounds_for_item(ix).unwrap(),
                            before,
                            "removing the closed rows must not nudge the transcript"
                        );
                    }
                })
                .unwrap();
        }
    }

    #[gpui::test]
    fn work_and_phase_disclosures_finish_at_their_natural_height_after_resizing(
        cx: &mut TestAppContext,
    ) {
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|_| TranscriptView::new())
            })
            .unwrap()
        });
        window
            .update(cx, |view, _, cx| {
                let tool = |id: &str| {
                    row(
                        "tool",
                        &serde_json::to_string(&ToolCall {
                            id: id.into(),
                            name: "Read".into(),
                            input: format!(r#"{{"file_path":"{id}.rs"}}"#),
                            output: String::new(),
                            state: ToolState::Completed,
                            panel: None,
                            display: None,
                        })
                        .unwrap(),
                    )
                };
                view.patch(
                    0,
                    vec![
                        row("user", "Check the layout"),
                        row(
                            "assistant",
                            &"Earlier commentary that wraps onto several lines. ".repeat(8),
                        ),
                        tool("first"),
                        tool("second"),
                        row(
                            "assistant",
                            "The final answer stays below the work.\n\nIts spacing stays fixed.",
                        ),
                    ],
                    cx,
                );
                view.list.pause_following_tail();
            })
            .unwrap();
        // Exercise first opening, nested tools and reopening at a new width,
        // without relying on any previously painted height.
        for width in [900., 320., 640.] {
            window
                .update(cx, |view, w, cx| {
                    w.resize(size(px(width), px(1200.)));
                    view.visible = true;
                    view.work_folds.insert(1, true);
                    view.phases.insert(2, true);
                    view.rebuild(1, cx);
                    view.motions.clear();
                    for row in view.rows.iter().filter(|row| row.work) {
                        view.motions.insert(
                            row.key,
                            Motion::new(
                                true,
                                false,
                                Instant::now() - std::time::Duration::from_secs(1),
                            ),
                        );
                    }
                    // Retain the finishing frame until its geometry is inspected.
                    view.visible = false;
                    view.list.scroll_to(ListOffset {
                        item_ix: 0,
                        offset_in_item: px(0.),
                    });
                    cx.notify();
                })
                .unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
            let finishing = window
                .update(cx, |view, _, cx| {
                    let bounds: Vec<_> = (0..view.rows.len())
                        .map(|ix| view.list.bounds_for_item(ix).unwrap())
                        .collect();
                    view.motions.clear();
                    view.list.remeasure_items(0..view.rows.len() + 1);
                    cx.notify();
                    bounds
                })
                .unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
            window.update(cx, |view, _, cx| {
                for (ix, before) in finishing.iter().enumerate() {
                    let after = view.list.bounds_for_item(ix).unwrap();
                    assert!((before.top() - after.top()).abs() < px(0.1));
                    assert!((before.size.height - after.size.height).abs() < px(0.1),
                        "finishing a disclosure must not move the content below it: {before:?} vs {after:?}");
                }
                assert!(view.action_anchors.contains_key(&(1, "copy")));
                assert!(view.action_anchors.contains_key(&(1, "note")));
                assert!(!view.action_anchors.contains_key(&(1, "activity")));
                view.work_folds.insert(1, false);
                view.rebuild(1, cx);
            }).unwrap();
        }
    }

    #[gpui::test]
    fn bot_turn_actions_stay_while_moving_between_its_rows_in_any_event_order(
        cx: &mut TestAppContext,
    ) {
        let view = cx.new(|_| {
            let mut view = TranscriptView::new();
            view.bot_mode("cat", 0xe86b5f, "BotCat");
            view
        });
        view.update(cx, |view, cx| {
            view.patch(
                0,
                vec![row("user", "Hi"), row("assistant", "Hello there")],
                cx,
            );
            // The next row reports its enter before the last one leaves.
            view.bot_hover(false, 1, 1, (1, 16), true, cx);
            view.bot_hover(false, 1, 1, (1, usize::MAX - 1), true, cx);
            view.bot_hover(false, 1, 1, (1, 16), false, cx);
            assert_eq!(view.hovered_turn.map(|(t, _)| t), Some(1));
            view.bot_hover(false, 1, 1, (1, usize::MAX - 1), false, cx);
            assert!(view.hovered_turn.is_none());
        });
    }

    #[gpui::test]
    fn bot_messages_stack_past_a_reaction_and_queued_bubbles_hand_over(cx: &mut TestAppContext) {
        let view = cx.new(|_| {
            let mut view = TranscriptView::new();
            view.bot_mode("cat", 0xe86b5f, "BotCat");
            view
        });
        view.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "nice"),
                    row("assistant", "<reaction>👍</reaction>"),
                    row("user", "what else"),
                ],
                cx,
            );
            assert!(
                view.stacks_on_next(0),
                "a reaction-only reply keeps the stack"
            );
            assert!(!view.stacks_on_next(2));
            view.set_pending(
                vec![PendingMessage {
                    id: "q".into(),
                    text: "Queued".into(),
                    error: None,
                    sent_at: None,
                    attachments: Vec::new(),
                    mode: native_code_core::delivery::SendMode::Queue,
                    delivery: native_code_core::delivery::DeliveryStatus::Queued,
                }],
                cx,
            );
            assert!(matches!(view.rows.last().unwrap().body, Body::Pending(0)));
            let born = view.pending_entrances["q"];
            view.streaming(true, cx);
            view.patch(3, vec![row("user", "Queued")], cx);
            view.set_pending(Vec::new(), cx);
            assert_eq!(
                view.entrances.get(&3),
                Some(&born),
                "delivery continues the same entrance without restarting it"
            );
            assert!(!view.rows.iter().any(|r| matches!(r.body, Body::Pending(_))));
            assert_eq!(view.list.item_count(), view.rows.len() + 1);
        });
    }

    #[gpui::test]
    fn bot_turns_merge_follow_ups_hide_live_prose_and_queue_above_the_work(
        cx: &mut TestAppContext,
    ) {
        let view = cx.new(|_| {
            let mut view = TranscriptView::new();
            view.bot_mode("cat", 0xe86b5f, "BotCat");
            view
        });
        let start = serde_json::to_string(&ToolCall {
            id: "t".into(),
            name: "exec_command".into(),
            input: r#"{"cmd":"'/Applications/Native Code.app/Contents/MacOS/native-code' app sessions.start --json '{}'"}"#.into(),
            output: r#"{"ok":true,"result":{"sessionId":776,"accepted":true}}"#.into(),
            state: ToolState::Completed,
            panel: None,
            display: None,
        })
        .unwrap();
        view.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Start a Luna session"),
                    row("assistant", "I'll start a Luna session."),
                    row("tool", &start),
                    row("assistant", "Started session 776."),
                    row("bot-system", "Session 776 finished"),
                    row("assistant", "Luna replied."),
                ],
                cx,
            );
            let headers = view
                .rows
                .iter()
                .filter(|r| matches!(r.body, Body::WorkLine { .. }))
                .count();
            let actions: Vec<_> = view
                .rows
                .iter()
                .filter_map(|r| match r.body {
                    Body::Actions { turn, .. } => Some(turn),
                    _ => None,
                })
                .collect();
            assert_eq!(
                headers, 1,
                "the follow-up continues the turn under one header"
            );
            assert_eq!(
                actions,
                vec![1],
                "one set of actions, at the end of the group"
            );
            assert!(
                !view.bot_prose_hidden(1),
                "the opening sentence shows before the work"
            );
            assert!(!view.bot_prose_hidden(3));
            assert!(
                view.rows
                    .iter()
                    .any(|r| matches!(r.body, Body::Launch(776))),
                "the accepted launch gets its card"
            );
            view.streaming(true, cx);
            assert!(
                view.rows
                    .iter()
                    .any(|r| matches!(r.body, Body::Launch(776))),
                "starting the next provider run must keep the existing launch card"
            );
            view.patch(6, vec![row("user", "And another thing")], cx);
            view.patch(7, vec![row("assistant", "Working on it")], cx);
            assert!(
                view.bot_prose_hidden(7),
                "a Bot message appears whole, not while it streams"
            );
            view.patch(8, vec![row("tool", &start)], cx);
            assert!(
                !view.bot_prose_hidden(7),
                "the finished opening sentence shows while the Bot works"
            );
            view.set_pending(
                vec![PendingMessage {
                    id: "q".into(),
                    text: "One more".into(),
                    error: None,
                    sent_at: None,
                    attachments: Vec::new(),
                    mode: native_code_core::delivery::SendMode::Queue,
                    delivery: native_code_core::delivery::DeliveryStatus::Queued,
                }],
                cx,
            );
            let pending = view
                .rows
                .iter()
                .position(|r| matches!(r.body, Body::Pending(0)))
                .unwrap();
            let header = view
                .rows
                .iter()
                .rposition(|r| matches!(r.body, Body::WorkLine { .. }))
                .unwrap();
            assert!(
                pending > header,
                "a message queued after the Bot spoke follows its words"
            );
        });
    }

    #[gpui::test]
    fn desktop_work_metadata_renders_once_after_the_reply_and_never_as_prose(
        cx: &mut TestAppContext,
    ) {
        let view = cx.new(|_| {
            let mut view = TranscriptView::new();
            view.bot_mode("cat", 0xe86b5f, "BotCat");
            view
        });
        view.update(cx, |view,cx| {
            view.patch(0,vec![
                row("user","Write a report"),
                row("bot-document",r#"{"id":"artifact:report","type":"document","documentId":"report","title":"Report","kind":"html"}"#),
                row("bot-launch",r#"{"sessionId":7,"title":"Review","cwd":"/repo","harness":"codex"}"#),
                row("assistant","Written and checked."),
            ],cx);
            assert_eq!(view.rows.iter().filter(|r| matches!(r.body,Body::BotCard(_))).count(),1);
            assert_eq!(view.rows.iter().filter(|r| matches!(r.body,Body::Launch(7))).count(),1);
            assert!(!view.rows.iter().any(|r| matches!(&r.body,Body::Plain(text) if text.contains("documentId") || text.contains("sessionId"))));
            assert!(!view.rows.iter().any(|r| r.work));
            let answer=view.rows.iter().position(|r| matches!(r.body,Body::Markdown(_))).unwrap();
            let document=view.rows.iter().position(|r| matches!(r.body,Body::BotCard(_))).unwrap();
            assert!(document > answer);
        });
    }

    #[gpui::test]
    fn bot_document_and_session_cards_are_one_line_like_react(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let start = serde_json::to_string(&ToolCall {
            id: "t".into(),
            name: "Bash".into(),
            input: r#"{"command":"native-code app sessions.start --json {}"}"#.into(),
            output: r#"{"ok":true,"result":{"sessionId":7,"accepted":true}}"#.into(),
            state: ToolState::Completed,
            panel: None,
            display: None,
        })
        .unwrap();
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(600.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        let mut view = TranscriptView::new();
                        view.bot_mode("cat", 0xe86b5f, "BotCat");
                        view.patch(
                            0,
                            vec![
                                row("user", "Start one and write it up"),
                                row("tool", &start),
                                row("assistant", "Started it."),
                                row(
                                    "bot-card",
                                    r#"{"id":"c","type":"document","documentId":"d","title":"Test Document"}"#,
                                ),
                            ],
                            cx,
                        );
                        view.set_launches(
                            HashMap::from([(
                                7,
                                LaunchView {
                                    title: "Fix the composer".into(),
                                    state: "working",
                                    harness: "codex".into(),
                                    cwd: "/tmp/project".into(),
                                    model: "gpt-6".into(),
                                    bot_name: Some("BotCat".into()),
                                    ..Default::default()
                                },
                            )]),
                            cx,
                        );
                        view
                    })
                },
            )
            .unwrap()
        });
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        let document = visual.debug_bounds("bot-artifact-card").unwrap();
        let session = visual.debug_bounds("bot-launch-card-7").unwrap();
        // ArtifactCard: min-h-[38px] and w-fit; the rich launched-session
        // card stacks header, title, metadata and status, at most 24rem wide.
        assert_eq!(document.size.height, px(38.));
        assert!(document.size.width < px(384.));
        assert!(session.size.height > px(60.));
        assert!(session.size.width <= px(384.));
    }

    #[gpui::test]
    fn automation_card_renders_live_state_and_emits_real_controls(cx: &mut TestAppContext) {
        use crate::bots::cards::CardAction;
        use std::cell::RefCell;
        use std::rc::Rc;
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(640.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        let mut view = TranscriptView::new();
                        view.bot_mode("cat", 0xe86b5f, "BotCat");
                        view.patch(
                            0,
                            vec![
                                row("user", "Schedule the morning digest"),
                                row("assistant", "Scheduled it for every day at 09:00."),
                                row(
                                    "bot-card",
                                    r#"{"id":"automation-a1","type":"automation","automationId":"a1","title":"Morning digest","trigger":"Daily at 09:00","triggerKind":"time","enabled":true,"cwd":"/work/native-code","runtimeMode":"auto","nextRunAt":4102444800000,"lastRunAt":null,"lastRunStatus":null,"deleted":false,"undoable":false}"#,
                                ),
                            ],
                            cx,
                        );
                        view
                    })
                },
            )
            .unwrap()
        });
        let root = window.root(cx).unwrap();
        let actions = Rc::new(RefCell::new(Vec::<serde_json::Value>::new()));
        let captured = actions.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&root, move |_, event: &CardAction, _| {
                captured.borrow_mut().push(event.0.clone());
            })
        });
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        visual.refresh().unwrap();
        let card = visual
            .debug_bounds("bot-automation-card-a1")
            .expect("automation card renders");
        assert!(card.size.width <= px(460.));
        assert!(visual.debug_bounds("bot-automation-title-a1").is_some());
        assert!(visual.debug_bounds("bot-automation-state-a1").is_some());
        assert!(visual.debug_bounds("bot-automation-runs-a1").is_some());
        assert!(visual.debug_bounds("bot-automation-toggle-a1").is_some());
        assert!(visual.debug_bounds("bot-automation-pause-a1").is_some());
        assert!(visual.debug_bounds("bot-automation-edit-a1").is_some());
        assert!(visual.debug_bounds("bot-automation-undo-a1").is_none());

        for (selector, action) in [
            ("bot-automation-toggle-a1", "toggle"),
            ("bot-automation-run-a1", "run"),
            ("bot-automation-pause-a1", "pause"),
            ("bot-automation-edit-a1", "edit"),
        ] {
            let bounds = visual.debug_bounds(selector).unwrap();
            visual.simulate_click(bounds.center(), Default::default());
            visual.run_until_parked();
            let actions = actions.borrow();
            let last = actions.last().expect("click emitted a card action");
            assert_eq!(last["type"], "automation");
            assert_eq!(last["action"], action);
            assert_eq!(last["automationId"], "a1");
        }
        let emitted = actions.borrow().len();

        // A paused automation offers Resume, while a deleted card offers only
        // the real Undo action (or a plain unavailable notice without one).
        window
            .update(visual, |view, _, cx| {
                view.patch(
                    2,
                    vec![
                        row(
                            "bot-card",
                            r#"{"id":"automation-a2","type":"automation","automationId":"a2","title":"Nightly review","trigger":"Weekdays at 02:00","triggerKind":"time","enabled":false,"cwd":"/work/native-code","runtimeMode":"supervised","nextRunAt":4102444800000,"lastRunAt":4102444700000,"lastRunStatus":"failed","lastRunError":"Provider unavailable","deleted":false,"undoable":false}"#,
                        ),
                        row(
                            "bot-card",
                            r#"{"id":"automation-a3","type":"automation","automationId":"a3","title":"Deleted review","trigger":"Daily at 09:00","enabled":true,"deleted":true,"undoable":true}"#,
                        ),
                        row(
                            "bot-card",
                            r#"{"id":"automation-a4","type":"automation","automationId":"a4","title":"Gone review","trigger":"Daily at 09:00","enabled":true,"deleted":true,"undoable":false}"#,
                        ),
                    ],
                    cx,
                );
            })
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("bot-automation-resume-a2").is_some());
        assert!(visual.debug_bounds("bot-automation-run-a2").is_some());
        assert!(visual.debug_bounds("bot-automation-pause-a2").is_none());
        assert!(visual.debug_bounds("bot-automation-undo-a3").is_some());
        assert!(visual.debug_bounds("bot-automation-run-a3").is_none());
        assert!(visual.debug_bounds("bot-automation-undo-a4").is_none());
        let undo = visual.debug_bounds("bot-automation-undo-a3").unwrap();
        visual.simulate_click(undo.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(actions.borrow().len(), emitted + 1);
        let last = actions.borrow().last().cloned().unwrap();
        assert_eq!(last["action"], "undo");
        assert_eq!(last["automationId"], "a3");
    }

    #[gpui::test]
    fn launch_card_tracks_live_states_dedupes_updates_and_opens_the_thread(
        cx: &mut TestAppContext,
    ) {
        use crate::bots::cards::CardAction;
        use std::cell::Cell;
        use std::rc::Rc;
        cx.update(|cx| cx.set_reduce_motion(true));
        let start = serde_json::to_string(&ToolCall {
            id: "t".into(),
            name: "Bash".into(),
            input: r#"{"command":"native-code app sessions.start --json {}"}"#.into(),
            output: r#"{"ok":true,"result":{"sessionId":7,"accepted":true}}"#.into(),
            state: ToolState::Completed,
            panel: None,
            display: None,
        })
        .unwrap();
        let working = LaunchView {
            title: "Review the release branch".into(),
            state: "working",
            harness: "codex".into(),
            cwd: "/work/native-code".into(),
            model: "gpt-6".into(),
            started_at: Some(native_code_core::time::now_ms().saturating_sub(5_000)),
            bot_name: Some("BotCat".into()),
            ..Default::default()
        };
        let initial = HashMap::from([(7, working.clone())]);
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(700.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        let mut view = TranscriptView::new();
                        view.bot_mode("cat", 0xe86b5f, "BotCat");
                        view.patch(
                            0,
                            vec![
                                row("user", "Start a thread and keep me posted"),
                                row("tool", &start),
                                row(
                                    "bot-launch",
                                    r#"{"sessionId":7,"title":"Review the release branch","cwd":"/work/native-code","harness":"codex"}"#,
                                ),
                                row("assistant", "Started it."),
                            ],
                            cx,
                        );
                        view.set_launches(initial.clone(), cx);
                        view
                    })
                },
            )
            .unwrap()
        });
        let root = window.root(cx).unwrap();
        let notifications = Rc::new(Cell::new(0usize));
        let notified = notifications.clone();
        let _observe = cx.update(|cx| {
            cx.observe(&root, move |_, _| {
                notified.set(notified.get() + 1);
            })
        });
        let opened = Rc::new(Cell::new(None::<i64>));
        let opened_event = opened.clone();
        let _sub = cx.update(|cx| {
            cx.subscribe(&root, move |_, event: &CardAction, _| {
                opened_event.set(event.0["sessionId"].as_i64());
            })
        });
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        // One card even though both the tool receipt and the legacy
        // `bot-launch` row name the same session.
        window
            .read_with(visual, |view, _| {
                assert_eq!(
                    view.rows
                        .iter()
                        .filter(|row| matches!(row.body, Body::Launch(7)))
                        .count(),
                    1
                );
                assert!(view.launch_ticker);
            })
            .unwrap();
        let card = visual.debug_bounds("bot-launch-card-7").unwrap();
        assert!(card.size.height > px(60.));
        assert!(visual.debug_bounds("bot-launch-title-7").is_some());
        assert!(visual.debug_bounds("bot-launch-project-7").is_some());
        assert!(visual.debug_bounds("bot-launch-model-7").is_some());
        assert!(visual.debug_bounds("bot-launch-state-7-running").is_some());
        assert!(visual.debug_bounds("bot-launch-elapsed-7").is_some());
        // Re-applying the identical views does not notify or rebuild the card.
        let before = notifications.get();
        window
            .update(visual, |view, _, cx| view.set_launches(initial.clone(), cx))
            .unwrap();
        visual.run_until_parked();
        assert_eq!(notifications.get(), before);
        // A settled turn turns the spinner into a green tick and duration.
        let done = HashMap::from([(
            7,
            LaunchView {
                state: "done",
                duration_ms: Some(4_200),
                ..working.clone()
            },
        )]);
        window
            .update(visual, |view, _, cx| view.set_launches(done, cx))
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(notifications.get() > before);
        assert!(visual.debug_bounds("bot-launch-state-7-running").is_none());
        assert!(
            visual
                .debug_bounds("bot-launch-state-7-completed")
                .is_some()
        );
        assert!(visual.debug_bounds("bot-launch-elapsed-7").is_some());
        // Clicking the card asks the caller to open the launched thread.
        let card = visual.debug_bounds("bot-launch-card-7").unwrap();
        visual.simulate_click(card.center(), Default::default());
        visual.run_until_parked();
        assert_eq!(opened.get(), Some(7));
        // Failure keeps the error visible and switches to the error state.
        let failed = HashMap::from([(
            7,
            LaunchView {
                state: "failed",
                duration_ms: Some(1_800),
                error: Some("Provider rejected the request".into()),
                ..working
            },
        )]);
        window
            .update(visual, |view, _, cx| view.set_launches(failed, cx))
            .unwrap();
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("bot-launch-state-7-failed").is_some());
        assert!(visual.debug_bounds("bot-launch-error-7").is_some());
        assert!(visual.debug_bounds("bot-launch-elapsed-7").is_some());
        // The card survives a transcript reload because its state is data,
        // not a running animation attached to the original message.
        let reloaded = cx.new(|_| {
            let mut view = TranscriptView::new();
            view.bot_mode("cat", 0xe86b5f, "BotCat");
            view
        });
        reloaded.update(cx, |view, cx| {
            view.patch(
                0,
                vec![
                    row("user", "Start a thread and keep me posted"),
                    row("tool", &start),
                ],
                cx,
            );
            view.set_launches(
                HashMap::from([(
                    7,
                    LaunchView {
                        title: "Review the release branch".into(),
                        state: "failed",
                        harness: "codex".into(),
                        cwd: "/work/native-code".into(),
                        model: "gpt-6".into(),
                        duration_ms: Some(1_800),
                        error: Some("Provider rejected the request".into()),
                        bot_name: Some("BotCat".into()),
                        ..Default::default()
                    },
                )]),
                cx,
            );
        });
        reloaded.read_with(cx, |view, _| {
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|row| matches!(row.body, Body::Launch(7)))
                    .count(),
                1
            );
            assert_eq!(view.launches[&7].state, "failed");
            assert_eq!(view.launches[&7].duration_ms, Some(1_800));
        });
    }

    #[gpui::test]
    fn bot_chat_rests_on_the_composer_and_slides_sent_messages_in(cx: &mut TestAppContext) {
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(600.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|_| {
                        let mut view = TranscriptView::new();
                        view.bot_mode("cat", 0xe86b5f, "BotCat");
                        view
                    })
                },
            )
            .unwrap()
        });
        let bubble_top = |w: &mut Window| {
            w.painted_quads()
                .into_iter()
                .filter(|q| {
                    q.corner_radii.top_left.0 > 0.
                        && q.corner_radii.top_left.0 * 2. == q.bounds.size.height.0
                })
                .map(|q| q.bounds.top().0 / w.scale_factor())
                .fold(None, |low: Option<f32>, top| {
                    Some(low.map_or(top, |l| l.max(top)))
                })
                .expect("single-line bubble is fully rounded")
        };
        // Loaded history neither animates nor starts at the top.
        window
            .update(cx, |view, _, cx| {
                view.patch(0, vec![row("user", "Earlier")], cx)
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, w, _| {
                assert!(view.entrances.is_empty(), "history must not slide in");
                assert!(
                    bubble_top(w) > 400.,
                    "a short Bot chat sits at the bottom, like justify-end"
                );
            })
            .unwrap();
        window
            .update(cx, |view, _, cx| {
                view.patch(
                    0,
                    vec![
                        row("user", "Hello"),
                        row("assistant", "<reaction>👍</reaction>"),
                    ],
                    cx,
                );
                view.streaming(true, cx);
                view.patch(2, vec![row("user", "A sent line")], cx);
                assert!(view.entrances.contains_key(&2), "the sent message enters");
                assert_eq!(view.reactions.get(&0).map(|r| r.0.as_str()), Some("👍"));
                view.entrances
                    .insert(2, Instant::now() - std::time::Duration::from_millis(10));
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        let entering = window
            .update(cx, |view, w, _| {
                assert!(
                    view.follow.offset > 0.,
                    "the chat glides up to the sent message instead of jumping"
                );
                bubble_top(w)
            })
            .unwrap();
        window
            .update(cx, |view, _, cx| {
                view.entrances.clear();
                cx.notify();
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        let settled = window.update(cx, |_, w, _| bubble_top(w)).unwrap();
        assert!(
            entering > settled + 10.,
            "a sent message rises into place ({entering} vs {settled})"
        );
    }

    #[gpui::test]
    fn prompt_rise_moves_the_painted_bubble_without_moving_its_scroll_anchor(
        cx: &mut TestAppContext,
    ) {
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(600.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| TranscriptView::new()),
            )
            .unwrap()
        });
        window
            .update(cx, |view, _, cx| {
                view.streaming(true, cx);
                view.patch(
                    0,
                    vec![row("user", "A single line"), row("assistant", "")],
                    cx,
                );
                view.streaming(false, cx);
                view.prompt_rise_pending = false;
                view.prompt_rise = Some((0, Instant::now() - std::time::Duration::from_millis(40)));
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        let (rising_y, scroll_anchor) = window
            .update(cx, |view, w, cx| {
                let bubble = w
                    .painted_quads()
                    .into_iter()
                    .find(|q| {
                        q.corner_radii.top_left.0 > 0.
                            && q.corner_radii.top_left.0 * 2. == q.bounds.size.height.0
                    })
                    .expect("single-line bubble is fully rounded");
                assert_eq!(
                    bubble.bounds.size.height.0 / w.scale_factor(),
                    36.,
                    "React's 20px line height plus 8px padding above and below"
                );
                let position = bubble.bounds.top().0 / w.scale_factor();
                let anchor = view.list.logical_scroll_top();
                view.prompt_rise =
                    Some((0, Instant::now() - std::time::Duration::from_millis(900)));
                cx.notify();
                (position, anchor)
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, w, _| {
                let bubble = w
                    .painted_quads()
                    .into_iter()
                    .find(|q| {
                        q.corner_radii.top_left.0 > 0.
                            && q.corner_radii.top_left.0 * 2. == q.bounds.size.height.0
                    })
                    .unwrap();
                let settled_y = bubble.bounds.top().0 / w.scale_factor();
                assert!(
                    rising_y > settled_y + 30.,
                    "the painted prompt must visibly rise, rather than only fade"
                );
                assert_eq!(
                    view.list.logical_scroll_top().item_ix,
                    scroll_anchor.item_ix
                );
                assert_eq!(
                    view.list.logical_scroll_top().offset_in_item,
                    scroll_anchor.offset_in_item
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn steered_prompts_read_in_flow_without_stealing_the_top_anchor(cx: &mut TestAppContext) {
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(600.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| TranscriptView::new()),
            )
            .unwrap()
        });
        window
            .update(cx, |view, _, cx| {
                view.patch(
                    0,
                    vec![
                        row("user", "Earlier question"),
                        row("assistant", "Earlier answer"),
                    ],
                    cx,
                );
                view.streaming(true, cx);
                view.patch(
                    2,
                    vec![row("user", "Start working"), row("assistant", "Working")],
                    cx,
                );
                settle(view, cx);
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();

        for start in [4, 7] {
            window
                .update(cx, |view, _, cx| {
                    view.list.scroll_by(px(-100.));
                    view.update_jump(cx);
                    assert!(!view.list.is_following_tail());
                    let mut continuation = row("user", " and its continuation");
                    continuation.first = false;
                    view.patch(
                        start,
                        vec![
                            row("user", "Change direction"),
                            continuation,
                            row("assistant", "Following the steer"),
                        ],
                        cx,
                    );
                    assert_eq!(
                        view.live_start, 2,
                        "steering keeps the provider turn running"
                    );
                    assert_eq!(
                        view.anchor_turn,
                        Some(2),
                        "a steer never replaces the prompt that opened the turn"
                    );
                    assert!(
                        view.prompt_rise.is_none(),
                        "a steer reads in flow, without a prompt rise"
                    );
                    assert!(view.list.is_following_tail());
                    assert!(!view.show_jump);
                    settle(view, cx);
                    let earlier = view
                        .rows
                        .iter()
                        .position(|row| row.key.0 == start - 1)
                        .expect("the assistant row before the steer");
                    let steer = view
                        .rows
                        .iter()
                        .position(|row| row.key.0 == start)
                        .expect("the steered prompt");
                    assert!(
                        earlier < steer,
                        "the steer reads below the reply that was already there"
                    );
                })
                .unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
        }

        window
            .update(cx, |view, _, cx| {
                view.list.scroll_by(px(-100.));
                let offset = view.list.logical_scroll_top();
                view.patch(0, view.source.clone(), cx);
                assert!(
                    !view.list.is_following_tail(),
                    "a replay must respect the reader's scroll"
                );
                assert_eq!(view.list.logical_scroll_top().item_ix, offset.item_ix);
                assert_eq!(
                    view.list.logical_scroll_top().offset_in_item,
                    offset.offset_in_item
                );
                assert!(
                    view.prompt_rise.is_none(),
                    "a replay must not repeat the entrance"
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn live_prompt_anchors_respect_history_visibility_and_the_anchor_preference(
        cx: &mut TestAppContext,
    ) {
        let entity = cx.new(|_| TranscriptView::new());
        entity.update(cx, |view, cx| {
            view.patch(0, vec![row("user", "Restored history")], cx);
            assert!(view.anchor_turn.is_none());
            assert!(view.prompt_rise.is_none());
            view.streaming(true, cx);
            view.visible(false, cx);
            view.patch(1, vec![row("user", "A steer while hidden")], cx);
            assert_eq!(view.anchor_turn, Some(1));
            assert!(view.prompt_rise.is_none());
            view.visible(true, cx);
            view.patch(1, vec![row("user", "A steer while hidden")], cx);
            assert!(
                view.prompt_rise.is_none(),
                "showing a tab must not replay a steer"
            );

            view.apply_preferences(
                &crate::settings::Preferences {
                    anchor_prompts: false,
                    ..Default::default()
                },
                cx,
            );
            view.list.pause_following_tail();
            view.patch(2, vec![row("user", "A steer with anchoring disabled")], cx);
            assert!(view.anchor_turn.is_none());
            assert!(view.prompt_rise.is_none());
            assert!(
                view.list.is_following_tail(),
                "a newly sent message still resumes following"
            );
        });
    }

    #[gpui::test]
    fn sent_prompt_stays_at_the_top_then_long_replies_follow_until_scrolled_away(
        cx: &mut TestAppContext,
    ) {
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(600.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| TranscriptView::new()),
            )
            .unwrap()
        });
        window
            .update(cx, |view, _, cx| {
                view.patch(
                    0,
                    vec![
                        row("user", "Earlier question"),
                        row("assistant", "Earlier answer"),
                    ],
                    cx,
                );
                view.streaming(true, cx);
                view.patch(
                    2,
                    vec![
                        row("user", "The newly sent prompt"),
                        row("assistant", "A short reply"),
                    ],
                    cx,
                );
                view.streaming(false, cx);
                settle(view, cx);
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, w, cx| {
                #[cfg(target_os = "macos")]
                {
                    let markers: Vec<_> = w
                        .painted_quads()
                        .into_iter()
                        .filter(|q| {
                            q.border_color
                                == gpui_apple::metal_renderer::edge_fade_marker(
                                    true,
                                    TOP_FADE * w.scale_factor(),
                                    BOTTOM_INSET * w.scale_factor(),
                                )
                                || q.border_color
                                    == gpui_apple::metal_renderer::edge_fade_marker(
                                        false,
                                        TOP_FADE * w.scale_factor(),
                                        BOTTOM_INSET * w.scale_factor(),
                                    )
                        })
                        .collect();
                    assert_eq!(
                        markers.len(),
                        2,
                        "both mask boundaries must be painted inside the viewport"
                    );
                    assert_eq!(markers[0].bounds, markers[1].bounds);
                }
                let prompt = view
                    .rows
                    .iter()
                    .position(|r| view.messages[r.message].start == 2)
                    .unwrap();
                let bounds = view.list.bounds_for_item(prompt).unwrap();
                assert!(
                    (bounds.top() - view.viewport.top()).abs() < px(1.),
                    "prompt row must stay at the top, below the list's fade padding"
                );
                assert!(view.list.is_following_tail());
                w.resize(size(px(700.), px(760.)));
                cx.notify();
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                let prompt = view
                    .rows
                    .iter()
                    .position(|r| view.messages[r.message].start == 2)
                    .unwrap();
                assert!(
                    (view.list.bounds_for_item(prompt).unwrap().top() - view.viewport.top()).abs()
                        < px(1.),
                    "resizing must retain the anchored prompt"
                );
                view.patch(
                    3,
                    vec![row(
                        "assistant",
                        &"A paragraph of streamed reply text.\n\n".repeat(80),
                    )],
                    cx,
                );
                settle(view, cx);
            })
            .unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert!(view.list.is_following_tail());
                view.list.scroll_by(px(-150.));
                view.update_jump(cx);
                assert!(view.show_jump);
                let offset = view.list.logical_scroll_top();
                view.patch(
                    3,
                    vec![row(
                        "assistant",
                        &"A paragraph of streamed reply text.\n\n".repeat(90),
                    )],
                    cx,
                );
                settle(view, cx);
                assert_eq!(view.list.logical_scroll_top().item_ix, offset.item_ix);
                assert_eq!(
                    view.list.logical_scroll_top().offset_in_item,
                    offset.offset_in_item
                );
                view.jump_to_bottom(cx);
                assert!(!view.show_jump && view.list.is_following_tail());
            })
            .unwrap();
    }

    fn delegation_row(
        id: &str,
        kind: &str,
        status: &str,
        text: &str,
        from: &str,
        to: &str,
        sent_at: u64,
    ) -> Row {
        let value = serde_json::json!({
            "id": id,
            "type": kind,
            "direction": if kind == "delegation-reply" { "incoming" } else { "outgoing" },
            "from": {"id": format!("{from}-id"), "name": from, "mascot": "cat", "color": 0xe25a9e},
            "to": {"id": format!("{to}-id"), "name": to, "mascot": "ghost", "color": 0x8b63e9},
            "text": text,
            "status": status,
            "sentAt": sent_at,
        });
        Row {
            role: "bot-card".into(),
            text: value.to_string(),
            first: true,
            sent_at: None,
        }
    }

    #[gpui::test]
    fn delegation_card_animation_is_keyed_by_card_and_respects_reduced_motion(
        cx: &mut TestAppContext,
    ) {
        let view = cx.new(|_| TranscriptView::new());
        let start = Instant::now();
        let card = serde_json::json!({
            "id": "card-a",
            "type": "delegation",
            "direction": "outgoing",
            "status": "sent",
            "from": {"id": "jefe", "name": "Jefe", "mascot": "cat", "color": 0xe25a9e},
            "to": {"id": "memoria", "name": "Memoria", "mascot": "ghost", "color": 0x8b63e9},
            "text": "Revisa el PR",
            "sentAt": 1,
        });
        view.update(cx, |view, _| {
            use std::time::Duration;
            let first = view.delegation_card_animation(&card, start, false);
            assert_eq!(first.entered, 0.);
            assert_eq!(first.status, None);
            assert!(first.animating, "a new card enters over its own clock");
            let mid =
                view.delegation_card_animation(&card, start + Duration::from_millis(160), false);
            assert!(mid.entered > 0. && mid.entered < 1.);
            assert_eq!(mid.status, None);
            assert!(mid.animating);
            let settled =
                view.delegation_card_animation(&card, start + Duration::from_millis(400), false);
            assert_eq!(settled.entered, 1.);
            assert!(!settled.animating);
            // Repainting the same value keeps the entrance clock unchanged.
            let repaint =
                view.delegation_card_animation(&card, start + Duration::from_millis(420), false);
            assert_eq!(repaint, settled);
            let born = view.delegation_motions["card-a"].born;
            assert_eq!(born, start);
            // A status change transitions the chip/state without restarting
            // the card's entrance.
            let mut replied = card.clone();
            replied["status"] = "replied".into();
            let changed_at = start + Duration::from_millis(500);
            let changed = view.delegation_card_animation(&replied, changed_at, false);
            assert_eq!(changed.entered, 1.);
            assert_eq!(changed.status, Some(0.));
            assert!(changed.animating);
            assert_eq!(view.delegation_motions["card-a"].born, born);
            let status_mid = view.delegation_card_animation(
                &replied,
                changed_at + Duration::from_millis(140),
                false,
            );
            let t = status_mid.status.expect("status transition progress");
            assert!(t > 0. && t < 1.);
            assert_eq!(status_mid.entered, 1.);
            let done = view.delegation_card_animation(
                &replied,
                changed_at + Duration::from_millis(400),
                false,
            );
            assert_eq!(done.status, Some(1.));
            assert!(!done.animating);
            let settled_repaint = view.delegation_card_animation(
                &replied,
                changed_at + Duration::from_millis(600),
                false,
            );
            assert_eq!(settled_repaint, done);
            // Reduced motion settles fresh and changed cards immediately.
            let mut other = card.clone();
            other["id"] = "card-b".into();
            let reduced_new = view.delegation_card_animation(&other, changed_at, true);
            assert_eq!(reduced_new, crate::bots::cards::DelegationMotion::default());
            assert!(!reduced_new.animating);
            assert!(view.delegation_motions["card-b"].status_born.is_none());
            let mut other_replied = other.clone();
            other_replied["status"] = "replied".into();
            let reduced_changed = view.delegation_card_animation(
                &other_replied,
                changed_at + Duration::from_millis(30),
                true,
            );
            assert_eq!(
                reduced_changed,
                crate::bots::cards::DelegationMotion::default()
            );
            assert!(!reduced_changed.animating);
            assert!(
                view.delegation_motions["card-b"].status_born.is_none(),
                "reduced motion records the state without scheduling a transition"
            );
            // Reduced motion also settles an in-flight card.
            let reduced_existing = view.delegation_card_animation(&card, changed_at, true);
            assert_eq!(
                reduced_existing,
                crate::bots::cards::DelegationMotion::default()
            );
            assert!(!reduced_existing.animating);
        });
    }

    #[gpui::test]
    fn delegation_cards_leave_air_before_messages_and_between_cards(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(900.), px(1000.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|_| {
                        let mut view = TranscriptView::new();
                        view.bot_mode("cat", 0xe86b5f, "BotCat");
                        view
                    })
                },
            )
            .unwrap()
        });
        let now = native_code_core::time::now_ms();
        let long =
            "Revisa el PR 42, resume los hallazgos y dime si hay riesgos antes de integrar. "
                .repeat(6);
        window
            .update(cx, |view, _, cx| {
                view.patch(
                    0,
                    vec![
                        row("user", "Start"),
                        delegation_row("c1", "delegation", "sent", &long, "Jefe", "Memoria", now),
                        delegation_row(
                            "c2",
                            "delegation-reply",
                            "replied",
                            "PR 42 revisado: sin bloqueos.",
                            "Memoria",
                            "Jefe",
                            now,
                        ),
                        row("assistant", "The answer after the delegation."),
                    ],
                    cx,
                );
                settle(view, cx);
            })
            .unwrap();
        for _ in 0..2 {
            window.update(cx, |_, _, cx| cx.notify()).unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
        }
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        let c1 = visual
            .debug_bounds("bot-delegation-card-c1")
            .expect("first delegation card");
        let c2 = visual
            .debug_bounds("bot-delegation-card-c2")
            .expect("second delegation card");
        assert_eq!(
            c2.top() - c1.bottom(),
            px(12.),
            "adjacent delegation cards share one 12px gap, never a double margin"
        );
        assert!(
            visual
                .debug_bounds("bot-delegation-state-c2-replied")
                .is_some(),
            "the reply card reports its Replied state"
        );
        let card_bottom = c2.bottom().as_f32();
        window
            .update(visual, |_, window, _| {
                let scale = window.scale_factor();
                let mut bubbles: Vec<_> = window
                    .painted_quads()
                    .into_iter()
                    .filter(|quad| quad.background == assistant_card_fill().into())
                    .map(|quad| quad.bounds / scale)
                    .filter(|bounds| bounds.top().0 >= card_bottom)
                    .collect();
                bubbles.sort_by(|a, b| a.top().0.total_cmp(&b.top().0));
                let bubble = bubbles.first().expect("assistant reply bubble");
                assert_eq!(
                    bubble.top().0 - card_bottom,
                    12.,
                    "a delegation card keeps a full 12px gap before the next message"
                );
            })
            .unwrap();
        // Long quoted text expands and re-clamps in place.
        let collapsed = c1;
        let toggle = visual
            .debug_bounds("bot-delegation-toggle-c1")
            .expect("a long delegation body offers Show more");
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        let expanded = visual.debug_bounds("bot-delegation-card-c1").unwrap();
        assert!(
            expanded.size.height > collapsed.size.height,
            "Show more reveals the full quoted message: {expanded:?} vs {collapsed:?}"
        );
        let toggle = visual
            .debug_bounds("bot-delegation-toggle-c1")
            .expect("expanded body offers Show less");
        visual.simulate_click(toggle.center(), Default::default());
        visual.run_until_parked();
        visual.refresh().unwrap();
        let collapsed_again = visual.debug_bounds("bot-delegation-card-c1").unwrap();
        assert_eq!(collapsed_again.size.height, collapsed.size.height);
    }
}

#[cfg(test)]
mod patch_gap_tests {
    use super::*;
    use gpui::TestAppContext;

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    #[gpui::test]
    fn patch_past_the_loaded_window_is_dropped_without_panicking(cx: &mut TestAppContext) {
        let view = cx.new(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.patch(0, vec![row("user", "Hello")], cx);
            view.patch(5, vec![row("assistant", "Beyond the window")], cx);
            assert_eq!(view.source.len(), 1);
            assert_eq!(view.source[0].text, "Hello");
        });
    }
}

#[cfg(test)]
mod incremental_tail_tests {
    use super::*;
    use gpui::TestAppContext;

    fn row(role: &str, text: &str) -> Row {
        Row {
            role: role.into(),
            text: text.into(),
            first: true,
            sent_at: None,
        }
    }

    fn call(index: usize, state: ToolState, output: &str) -> Row {
        let mut tool = ToolCall::new(&format!("call-{index}"), "Bash");
        tool.input = format!(r#"{{"command":"cargo check --step {index}"}}"#);
        tool.output = output.to_owned();
        tool.state = state;
        row("tool", &serde_json::to_string(&tool).unwrap())
    }

    #[gpui::test]
    fn tool_burst_joins_the_phase_incrementally_and_folds_into_one_answer(cx: &mut TestAppContext) {
        let view = cx.new(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.visible = false;
            view.streaming = true;
            view.live_steps = true;
            view.patch(0, vec![row("user", "Run checks")], cx);
            let mut source_len = view.source.len();
            for index in 0..40 {
                view.patch(source_len, vec![call(index, ToolState::Running, "")], cx);
                source_len += 1;
                view.patch(
                    source_len - 1,
                    vec![call(index, ToolState::Completed, &"ok\n".repeat(32))],
                    cx,
                );
                assert_eq!(view.source.len(), source_len);
                assert_eq!(view.messages.len(), source_len);
                let header = view
                    .rows
                    .iter()
                    .find_map(|row| match &row.body {
                        Body::Phase {
                            group,
                            steps,
                            active,
                            ..
                        } => Some((*group, *steps, *active)),
                        _ => None,
                    })
                    .expect("phase header");
                assert_eq!(header, (1, index + 1, true));
                let tools: Vec<_> = view
                    .rows
                    .iter()
                    .filter_map(|row| match row.body {
                        Body::Tool {
                            group: Some(1),
                            tail,
                            ..
                        } => Some((row.key.0, tail)),
                        _ => None,
                    })
                    .collect();
                assert_eq!(tools.len(), index + 1);
                assert!(
                    tools[..tools.len() - 1].iter().all(|(_, tail)| !*tail),
                    "only the last tool closes the rail"
                );
                assert_eq!(tools.last(), Some(&(source_len - 1, true)));
                assert_eq!(
                    view.rows
                        .iter()
                        .filter(|row| matches!(row.body, Body::Actions { .. }))
                        .count(),
                    1,
                    "transient actions row is replaced, not duplicated"
                );
                let cached = view.turn_cache.get(&1).expect("turn cache");
                assert_eq!(cached.work_rows.len(), index + 1);
                assert_eq!(
                    view.activity
                        .as_ref()
                        .and_then(|activity| activity.phases().at(1))
                        .map(|group| group.steps),
                    Some(index + 1)
                );
            }
            // The answer folds the whole phase and the cached turn follows the
            // streaming prose without touching the tool rows again.
            view.patch(source_len, vec![row("assistant", "All checks pass.")], cx);
            source_len += 1;
            assert_eq!(
                view.fold_targets.get(&1).copied().flatten(),
                Some(source_len - 1)
            );
            assert_eq!(
                view.rows
                    .iter()
                    .filter(|row| matches!(row.body, Body::Tool { .. }))
                    .count(),
                0
            );
            let work_lines: Vec<_> = view
                .rows
                .iter()
                .filter_map(|row| match &row.body {
                    Body::WorkLine { turn, failed, .. } => Some((*turn, *failed)),
                    _ => None,
                })
                .collect();
            assert_eq!(work_lines, vec![(1, 0)]);
            view.patch(
                source_len - 1,
                vec![row("assistant", "All checks pass. Done.")],
                cx,
            );
            assert_eq!(view.messages.len(), source_len);
            let work_lines = view
                .rows
                .iter()
                .filter(|row| matches!(row.body, Body::WorkLine { .. }))
                .count();
            assert_eq!(work_lines, 1);
            let cached = view.turn_cache.get(&1).expect("turn cache");
            assert_eq!(cached.work_rows.len(), 40);
        });
    }

    #[gpui::test]
    fn bot_tool_burst_takes_the_tail_path_without_growing_rows(cx: &mut TestAppContext) {
        let view = cx.new(|_| TranscriptView::new());
        view.update(cx, |view, cx| {
            view.visible = false;
            view.bot_mode("cat", 0xe86b5f, "BotCat");
            view.show_activity = false;
            view.streaming = true;
            view.patch(0, vec![row("user", "Run checks")], cx);
            let mut source_len = view.source.len();
            let tail_before = view.tail_rebuilds;
            for index in 0..40 {
                view.patch(source_len, vec![call(index, ToolState::Running, "")], cx);
                source_len += 1;
                assert_eq!(view.tail_rebuilds, tail_before + index * 2 + 1);
                assert!(
                    view.rows.len() <= 6,
                    "bot rows grow during a tool burst: {}",
                    view.rows.len()
                );
                assert!(
                    view.rows
                        .iter()
                        .filter(|row| matches!(row.body, Body::Actions { .. }))
                        .count()
                        <= 1,
                    "transient actions row duplicated"
                );
                view.patch(
                    source_len - 1,
                    vec![call(index, ToolState::Completed, &"ok\n".repeat(32))],
                    cx,
                );
                assert_eq!(view.tail_rebuilds, tail_before + (index + 1) * 2);
                assert!(view.rows.len() <= 6);
                assert_eq!(
                    view.rows
                        .iter()
                        .filter(|row| matches!(row.body, Body::Tool { .. }))
                        .count(),
                    0,
                    "Bot tools stay in the activity trail"
                );
            }
            let tail_after_tools = view.tail_rebuilds;
            view.patch(source_len, vec![row("assistant", "All checks pass.")], cx);
            source_len += 1;
            assert_eq!(view.tail_rebuilds, tail_after_tools);
            assert!(view.rows.len() <= 8);
            assert!(
                view.rows
                    .iter()
                    .filter(|row| matches!(row.body, Body::Actions { .. }))
                    .count()
                    <= 1
            );
            // Bot prose rebuilds the group (follow-ups and hidden prose can
            // move), unlike the tool burst.
            view.patch(
                source_len - 1,
                vec![row("assistant", "All checks pass. Done.")],
                cx,
            );
            assert_eq!(view.tail_rebuilds, tail_after_tools);
            assert_eq!(view.messages.len(), source_len);
        });
    }
}
