//! Who sits in the dock, and how a seat looks: its face and the badge that
//! says what it is doing.
use super::*;
use super::{
    shape::SEAT,
    tokens::{ON_BEAD, Tokens, UNREAD, WAITING, WORKING, bead, tokens},
};
use gpui::Hsla;
use native_code_core::project_appearance::ProjectAppearance;
use std::time::Duration;

const FACE: f32 = 40.;
/// Cut off a Bot's face all around. A swaying sprite picks up its neighbor's
/// pixels from the atlas along its edge.
const TRIM: f32 = 2.;
/// Where a badge sits, past the seat's lower right corner.
const BADGE_OUT: (f32, f32) = (6., 4.);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SeatId {
    Bot(String),
    Thread(i64),
}

impl SeatId {
    /// The part of an element id that names this seat.
    pub(super) fn key(&self) -> String {
        match self {
            Self::Bot(id) => format!("bot-{id}"),
            Self::Thread(id) => format!("thread-{id}"),
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) enum Face {
    Bot {
        mascot: String,
        color: u32,
        state: &'static str,
    },
    Project {
        path: String,
        appearance: Box<ProjectAppearance>,
    },
}

/// What a seat has to say. Only one thing at a time: the first that applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mood {
    Waiting,
    Working,
    Unread(usize),
    Done,
    Idle,
}

impl Mood {
    fn of(bot: &DockBot) -> Self {
        match bot.state {
            "waiting" | "blocked" => Self::Waiting,
            "working" | "thinking" => Self::Working,
            _ if bot.unread > 0 => Self::Unread(bot.unread),
            _ => Self::Idle,
        }
    }

    /// Whether a turn ended with something to read.
    pub(super) fn finished(self) -> bool {
        matches!(self, Self::Unread(_) | Self::Done)
    }

    pub(super) fn word(self) -> String {
        match self {
            Self::Waiting => "Needs you".into(),
            Self::Working => "Working".into(),
            Self::Unread(1) => "1 new reply".into(),
            Self::Unread(count) => format!("{count} new replies"),
            Self::Done => "Done".into(),
            Self::Idle => "Idle".into(),
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Seat {
    pub id: SeatId,
    pub name: String,
    /// The project a thread runs in; empty for a Bot.
    pub place: String,
    pub face: Face,
    /// Stays while idle. The others visit while they have something to say.
    pub fixed: bool,
    pub mood: Mood,
    pub activity: String,
    pub started_at: Option<u64>,
    pub took: Option<u64>,
}

impl Seat {
    pub(super) fn bot(bot: DockBot, fixed: bool) -> Self {
        Self {
            mood: Mood::of(&bot),
            id: SeatId::Bot(bot.id),
            name: bot.label,
            place: String::new(),
            face: Face::Bot {
                mascot: bot.mascot,
                color: bot.color,
                // The badge says it works; a busy face would say it twice.
                state: if bot_busy(bot.state) {
                    "idle"
                } else {
                    bot.state
                },
            },
            fixed,
            activity: String::new(),
            started_at: None,
            took: None,
        }
    }

    /// The color its messages are tinted with.
    pub(super) fn color(&self) -> u32 {
        match &self.face {
            Face::Bot { color, .. } => *color,
            Face::Project { path, appearance } => appearance.color(path),
        }
    }

    /// Where a thread runs, what it is doing and for how long.
    pub(super) fn line(&self, now: u64) -> String {
        let time = self
            .started_at
            .map(|at| now.saturating_sub(at))
            .or(self.took)
            .map(live_agents::live_elapsed);
        [self.place.clone(), self.activity.clone()]
            .into_iter()
            .chain(time)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub(super) fn label(&self) -> String {
        [self.name.clone(), self.place.clone(), self.mood.word()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Its face, `side` across: a Bot's own, or a thread's project on a tile.
    pub(super) fn face(&self, side: f32, still: bool, tokens: &Tokens) -> AnyElement {
        let side = side.round();
        match &self.face {
            Face::Bot {
                mascot,
                color,
                state,
            } => div()
                .size(px(side))
                .flex_shrink_0()
                .p(px(TRIM))
                .child(
                    div().size_full().overflow_hidden().child(
                        div()
                            .size(px(side))
                            .m(px(-TRIM))
                            .child(crate::bots::avatar::avatar(
                                mascot, *color, state, side, still,
                            )),
                    ),
                )
                .into_any_element(),
            Face::Project { path, appearance } => div()
                .size(px(side))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(tokens.surface)
                .child(crate::project_settings::project_icon(
                    appearance,
                    path,
                    (side * 0.6).round(),
                ))
                .into_any_element(),
        }
    }
}

/// A seat's face with its badge, filling the seat at `scale`.
pub(super) fn portrait(seat: &Seat, scale: f32, bump: f32, still: bool) -> AnyElement {
    let tokens = tokens();
    div()
        .relative()
        .size(px(SEAT * scale))
        .flex()
        .items_center()
        .justify_center()
        .child(seat.face(FACE * scale, still, &tokens))
        .when(scale > 0.5, |d| {
            d.children(badge(seat, bump, &tokens).map(|badge| {
                div()
                    .absolute()
                    .right(px(-BADGE_OUT.0))
                    .bottom(px(-BADGE_OUT.1))
                    .child(badge)
            }))
        })
        .into_any_element()
}

/// The badge, ringed with the body's color so it reads as cut out of the face.
fn badge(seat: &Seat, bump: f32, tokens: &Tokens) -> Option<AnyElement> {
    let ring = |size: f32| {
        div()
            .h(px(size))
            .min_w(px(size))
            .p(px(2.5))
            .rounded_full()
            .bg(tokens.body)
    };
    let round = |size: f32| {
        div()
            .h(px((size * bump).round()))
            .min_w(px((size * bump).round()))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
    };
    let key = seat.id.key();
    let badge = match seat.mood {
        Mood::Idle => return None,
        Mood::Waiting => ring(23.).child(
            round(18.)
                .bg(bead(WAITING.0, WAITING.1))
                .debug_selector(move || format!("dock-waiting-{key}"))
                .text_size(px(12.))
                .line_height(px(18.))
                .font_weight(FontWeight::EXTRA_BOLD)
                .text_color(rgb(ON_BEAD))
                .child("?"),
        ),
        Mood::Unread(count) => ring(23.).child(
            round(18.)
                .px(px(4.))
                .bg(bead(UNREAD.0, UNREAD.1))
                .debug_selector(move || format!("dock-unread-{key}"))
                .text_size(px(12.))
                .line_height(px(18.))
                .font_weight(FontWeight::EXTRA_BOLD)
                .text_color(rgb(ON_BEAD))
                .child(if count > 9 {
                    "9+".to_owned()
                } else {
                    count.to_string()
                }),
        ),
        Mood::Done => ring(21.).child(
            round(16.)
                .bg(tokens.success)
                .debug_selector(move || format!("dock-done-{key}"))
                .child(icon("check", 11.).text_color(tokens.body)),
        ),
        Mood::Working => ring(21.)
            .debug_selector(move || format!("dock-working-{key}"))
            .child(hopping_beads(&seat.id, tokens.surface)),
    };
    Some(badge.into_any_element())
}

/// Three beads that hop in turn while a seat works.
fn hopping_beads(id: &SeatId, fill: Hsla) -> AnyElement {
    const PERIOD: Duration = Duration::from_millis(960);
    crate::pulse::looping(
        SharedString::from(format!("dock-beads-{}", id.key())),
        PERIOD,
        crate::pulse::Rate::Half,
        move |fraction| {
            div()
                .w(px(30.))
                .h(px(16.))
                .rounded_full()
                .bg(fill)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(1.))
                .children(WORKING.iter().enumerate().map(|(index, (top, bottom))| {
                    div()
                        .relative()
                        .top(px(-1.75 * hop(fraction - index as f32 * 0.135)))
                        .size(px(7.))
                        .rounded_full()
                        .bg(bead(*top, *bottom))
                }))
                .into_any()
        },
    )
    .into_any_element()
}

/// How high a bead is at a moment of the loop: up and down in its first half,
/// then a rest.
pub(super) fn hop(fraction: f32) -> f32 {
    let at = fraction.rem_euclid(1.);
    if at > 0.5 {
        return 0.;
    }
    (at * 2. * std::f32::consts::PI).sin()
}
