//! One semantic state language for every worker, thread, job and card.
//!
//! States read the same way everywhere: a tone that clears WCAG AA in both
//! themes, a glyph that identifies the state at a glance, a chip with an
//! optional breathing dot while active, a ringed status tile for cards and an
//! animated 3×3 spinner for work in flight. Clocks are tabular so ticking
//! numbers do not jitter. The strictly monochrome default keeps bot chrome
//! neutral (see [`bot_fill`]); semantic tones stay reserved for state.
use crate::pulse::{self, Rate};
use crate::theme::*;
use gpui::{AnyElement, Div, ElementId, FontWeight, Hsla, SharedString, div, prelude::*, px, rgb};
use native_code_core::transcript::NoticeStatus;
use std::f32::consts::TAU;
use std::time::Duration;

/// The states shared by jobs, processes, threads, workers and Bot rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Running,
    Waiting,
    NeedsYou,
    Completed,
    Failed,
    Cancelled,
    Idle,
}

impl State {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Waiting => "Waiting",
            Self::NeedsYou => "Needs you",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
            Self::Idle => "Idle",
        }
    }

    /// Whether the state represents work still in flight (animated dot/spinner).
    pub(crate) fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting | Self::NeedsYou)
    }

    /// Text/chip tone, tuned per theme to clear WCAG AA on chrome surfaces.
    pub(crate) fn tone(self) -> Hsla {
        let light = is_light();
        match self {
            Self::Completed => rgb(if light { 0x0c6f4e } else { 0x4ade80 }).into(),
            Self::Failed => rgb(if light { 0xb42318 } else { 0xf87171 }).into(),
            Self::Running => accent_text(),
            Self::Waiting | Self::NeedsYou | Self::Cancelled => {
                rgb(if light { 0x8a5a00 } else { 0xfbbf24 }).into()
            }
            Self::Idle => content(if light { 0.7 } else { 0.6 }),
        }
    }

    /// Dot/indicator fill; waiting/blocked keeps the semantic amber used by
    /// the sidebar and dock.
    pub(crate) fn indicator(self) -> Hsla {
        match self {
            Self::Completed => status_ok(),
            Self::Failed => status_fail(),
            Self::Running => accent_text(),
            Self::Waiting | Self::NeedsYou | Self::Cancelled => status_warn(),
            Self::Idle => content(0.4),
        }
    }

    /// Small inline glyph for the state.
    pub(crate) fn glyph(self) -> &'static str {
        match self {
            Self::Running => "loader-03",
            Self::Waiting => "clock",
            Self::NeedsYou => "alert-circle",
            Self::Completed => "check",
            Self::Failed => "close",
            Self::Cancelled => "cancel-01",
            Self::Idle => "circle-dashed",
        }
    }

    /// Maps a chat's `bot_state` (`thinking`, `working`, `waiting`, `blocked`,
    /// `done`, `idle`) to the shared semantic state.
    pub(crate) fn from_bot_state(state: &str) -> Self {
        match state {
            "thinking" | "working" => Self::Running,
            "waiting" | "blocked" => Self::NeedsYou,
            "done" => Self::Completed,
            _ => Self::Idle,
        }
    }

    /// Maps a thread/card status slug to the shared state.
    pub(crate) fn from_status_slug(status: &str) -> Self {
        match status {
            "thinking" | "working" | "running" | "started" | "steered" => Self::Running,
            "waiting" | "blocked" | "queued" | "pending" | "sent" => Self::Waiting,
            "waiting_account" | "needs-you" | "needs_you" | "input" => Self::NeedsYou,
            "completed" | "complete" | "succeeded" | "done" | "replied" | "subscribed"
            | "delivered" => Self::Completed,
            "failed" | "error" | "errored" => Self::Failed,
            "cancelled" | "canceled" | "stopped" | "skipped" => Self::Cancelled,
            _ => Self::Idle,
        }
    }

    pub(crate) fn from_notice(status: NoticeStatus) -> Self {
        match status {
            NoticeStatus::Completed => Self::Completed,
            NoticeStatus::Failed => Self::Failed,
            NoticeStatus::Running => Self::Running,
            NoticeStatus::Cancelled => Self::Cancelled,
            NoticeStatus::Warning => Self::Waiting,
            NoticeStatus::Info => Self::Idle,
        }
    }
}

/// Shared tone entry point used by notices (kept AA in dark and light).
pub(crate) fn tone(state: State) -> Hsla {
    state.tone()
}

/// A tabular elapsed clock: `0:42`, `1:12`, `1:02:03`.
pub(crate) fn clock(ms: u64) -> String {
    let total = ms / 1000;
    let (hours, minutes, seconds) = (total / 3600, (total % 3600) / 60, total % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Short human duration matching the activity/turn meta (`40ms`, `1.2s`,
/// `12s`, `2m 5s`).
pub(crate) fn duration(ms: u64) -> String {
    if ms < 1000 {
        return format!("{}ms", ms.max(1));
    }
    let secs = ms as f32 / 1000.;
    if ms < 60_000 {
        if secs < 10. {
            format!("{secs:.1}s")
        } else {
            format!("{secs:.0}s")
        }
    } else {
        let whole = ms / 1000;
        format!("{}m {}s", whole / 60, whole % 60)
    }
}

/// Compact relative time for sidebar rows: `now`, `5m`, `3h`, `2d`, or a short
/// calendar date beyond a week. `at == 0` yields an empty label.
pub(crate) fn relative_time(at: u64, now: u64) -> String {
    if at == 0 {
        return String::new();
    }
    let delta = now.saturating_sub(at);
    if delta < 60_000 {
        return "now".into();
    }
    if delta < 3_600_000 {
        return format!("{}m", delta / 60_000);
    }
    if delta < 86_400_000 {
        return format!("{}h", delta / 3_600_000);
    }
    if delta < 7 * 86_400_000 {
        return format!("{}d", delta / 86_400_000);
    }
    use chrono::Datelike;
    chrono::DateTime::from_timestamp_millis(i64::try_from(at).ok().unwrap_or(i64::MAX))
        .map(|date| {
            let date = date.with_timezone(&chrono::Local);
            format!("{} {}", date.day(), date.format("%b"))
        })
        .unwrap_or_default()
}

/// Bot status fill: the Bot's own color under opt-in palettes, and neutral
/// luminance steps plus semantic amber for "needs you" in the monochrome
/// default. The bot color stays on its avatar glyph only.
pub(crate) fn bot_fill(state: &str, color: u32) -> Hsla {
    if accent_is_neutral() {
        return match state {
            "waiting" | "blocked" => status_warn(),
            "thinking" | "working" => content(0.9),
            "done" => content(0.5),
            _ => content(0.3),
        };
    }
    match state {
        "thinking" | "working" | "done" => rgb(color).into(),
        "waiting" | "blocked" => accent_color(),
        _ => content(0.3),
    }
}

/// Ink for a Bot's state text, keeping semantic amber for "needs you".
pub(crate) fn bot_text(state: &str, resting: f32) -> Hsla {
    if matches!(state, "waiting" | "blocked") {
        if accent_is_neutral() {
            status_warn()
        } else {
            accent_color()
        }
    } else {
        content(resting)
    }
}

fn dot_frame(color: Hsla, size: f32, pulse: f32) -> AnyElement {
    let scale = 1.0 + 0.22 * pulse;
    let alpha = 1.0 - 0.28 * pulse;
    div()
        .size(px(size * 1.6))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(size * scale))
                .flex_shrink_0()
                .rounded_full()
                .bg(color.opacity(alpha)),
        )
        .into_any_element()
}

/// A state dot: breathing while the state is active, solid at rest, hollow
/// for [`State::Idle`]. Holds still under reduced motion.
pub(crate) fn dot(id: impl Into<ElementId>, state: State, reduced: bool, size: f32) -> AnyElement {
    let color = state.indicator();
    if state == State::Idle {
        return idle_dot(color, size);
    }
    pulse_dot(id, color, state.is_active(), reduced, size)
}

/// A pulsing dot for a caller-owned color (Bot rows keep their palette tint).
pub(crate) fn pulse_dot(
    id: impl Into<ElementId>,
    color: Hsla,
    active: bool,
    reduced: bool,
    size: f32,
) -> AnyElement {
    let id = id.into();
    if active && !reduced {
        pulse::looping(id, Duration::from_millis(1_400), Rate::Half, move |phase| {
            let pulse = 0.5 - 0.5 * (phase * TAU).cos();
            div()
                .flex()
                .items_center()
                .justify_center()
                .child(dot_child(color, size, pulse))
        })
        .into_any_element()
    } else {
        dot_frame(color, size, 0.)
    }
}

fn dot_child(color: Hsla, size: f32, pulse: f32) -> Div {
    let scale = 1.0 + 0.22 * pulse;
    let alpha = 1.0 - 0.28 * pulse;
    div()
        .size(px(size * 1.6))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(size * scale))
                .flex_shrink_0()
                .rounded_full()
                .bg(color.opacity(alpha)),
        )
}

fn idle_dot(color: Hsla, size: f32) -> AnyElement {
    div()
        .size(px(size * 1.6))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(size))
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(color.opacity(0.6)),
        )
        .into_any_element()
}

/// A semantic chip: breathing dot (static under reduced motion), tone, label.
/// The caller's `id` keys the dot's shared-clock loop.
pub(crate) fn chip_labeled(
    id: impl Into<ElementId>,
    state: State,
    label: impl Into<SharedString>,
    reduced: bool,
) -> Div {
    let id = id.into();
    let label = label.into();
    let color = state.tone();
    let light = is_light();
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(5.))
        .h(px(20.))
        .px(px(7.))
        .rounded_full()
        .border_1()
        .border_color(color.opacity(if light { 0.18 } else { 0.24 }))
        .bg(color.opacity(if light { 0.085 } else { 0.13 }))
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(dot(id, state, reduced, 5.))
        .child(label)
}

/// A status icon inside a ring/surface tile: check in a ring when done,
/// spinner while running, x when failed, cancel when cancelled.
pub(crate) fn state_ring(id: impl Into<ElementId>, state: State, size: f32, reduced: bool) -> Div {
    let color = state.tone();
    let light = is_light();
    let glyph: AnyElement = if state == State::Running && !reduced {
        div()
            .size(px(14.))
            .flex()
            .items_center()
            .justify_center()
            .child(crate::session_mark::spinner(id, Rate::Smooth))
            .into_any_element()
    } else {
        icon(state.glyph(), (size * 0.46).max(11.))
            .text_color(color)
            .into_any_element()
    };
    div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(color.opacity(if light { 0.08 } else { 0.12 }))
        .border_1()
        .border_color(color.opacity(if light { 0.22 } else { 0.3 }))
        .child(glyph)
}

/// Bare semantic glyph in the state's tone, for compact lists.
pub(crate) fn state_icon(state: State, side: f32) -> gpui::Svg {
    icon(state.glyph(), side).text_color(state.tone())
}

/// Right-panel tabular numeral feature, shared by clocks and counters.
pub(crate) fn tabular() -> gpui::FontFeatures {
    crate::right_panel::tabular()
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn semantic_tones_meet_wcag_aa_in_dark_and_light_themes() {
        for theme in ["dark", "light"] {
            let preferences = crate::settings::Preferences {
                theme: theme.into(),
                ..Default::default()
            };
            crate::theme::configure(&preferences, false);
            let background = background_base();
            for state in [
                State::Running,
                State::Waiting,
                State::NeedsYou,
                State::Completed,
                State::Failed,
                State::Cancelled,
                State::Idle,
            ] {
                let ratio = contrast_over(tone(state), background);
                assert!(
                    ratio >= 4.5,
                    "{theme} {state:?} contrast {ratio:.2} is below AA"
                );
                // The chip lays its tone over a faint wash of the same hue.
                let wash = tone(state).opacity(if is_light() { 0.085 } else { 0.13 });
                let flat: Hsla = {
                    let fg = wash.to_rgb();
                    let bg = background.to_rgb();
                    gpui::Rgba {
                        r: fg.r * fg.a + bg.r * (1. - fg.a),
                        g: fg.g * fg.a + bg.g * (1. - fg.a),
                        b: fg.b * fg.a + bg.b * (1. - fg.a),
                        a: 1.,
                    }
                    .into()
                };
                let chip_ratio = contrast_over(tone(state), flat);
                assert!(
                    chip_ratio >= 4.5,
                    "{theme} {state:?} chip contrast {chip_ratio:.2} is below AA"
                );
            }
        }
    }

    #[test]
    fn clocks_and_relative_times_read_as_tabular_values() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(42_000), "0:42");
        assert_eq!(clock(72_000), "1:12");
        assert_eq!(clock(3_723_000), "1:02:03");
        assert_eq!(duration(40), "40ms");
        assert_eq!(duration(1_200), "1.2s");
        assert_eq!(duration(12_000), "12s");
        assert_eq!(duration(125_000), "2m 5s");
        let now = 1_800_000_000_000u64;
        assert_eq!(relative_time(0, now), "");
        assert_eq!(relative_time(now - 30_000, now), "now");
        assert_eq!(relative_time(now - 5 * 60_000, now), "5m");
        assert_eq!(relative_time(now - 2 * 3_600_000, now), "2h");
        assert_eq!(relative_time(now - 3 * 86_400_000, now), "3d");
    }

    #[test]
    fn states_map_consistently_from_bots_threads_and_notices() {
        assert_eq!(State::from_bot_state("thinking"), State::Running);
        assert_eq!(State::from_bot_state("working"), State::Running);
        assert_eq!(State::from_bot_state("waiting"), State::NeedsYou);
        assert_eq!(State::from_bot_state("blocked"), State::NeedsYou);
        assert_eq!(State::from_bot_state("done"), State::Completed);
        assert_eq!(State::from_bot_state("idle"), State::Idle);
        assert_eq!(State::from_notice(NoticeStatus::Failed), State::Failed);
        assert_eq!(State::from_notice(NoticeStatus::Running), State::Running);
        assert_eq!(
            State::from_notice(NoticeStatus::Cancelled),
            State::Cancelled
        );
        assert_eq!(State::from_status_slug("working"), State::Running);
        assert_eq!(State::from_status_slug("replied"), State::Completed);
        assert_eq!(State::from_status_slug("failed"), State::Failed);
        assert_eq!(State::from_status_slug("queued"), State::Waiting);
        for state in [State::Running, State::Waiting, State::Completed] {
            assert!(state.is_active() == matches!(state, State::Running | State::Waiting));
        }
        assert!(!State::Failed.is_active());
        assert!(State::NeedsYou.is_active());
        assert_eq!(State::NeedsYou.label(), "Needs you");
    }
}
