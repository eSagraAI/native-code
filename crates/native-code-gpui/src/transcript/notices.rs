//! What a provider slips into the transcript: reports about background jobs
//! and supervised processes, and notes such as an advisor's.
//!
//! A job is drawn by [`super::job_card`]; the words it uses come from here. A
//! note is text someone wrote, so it stays readable in place.
use super::TranscriptView;
use crate::status::State;
use crate::theme::*;
use gpui::{AnyElement, Context, Div, Role, div, prelude::*, px};
use native_code_core::transcript::{Interjection, NoticeCard, NoticeStatus};

pub(super) fn line_is_error(line: &str, exit_code: Option<i32>) -> bool {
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

pub(super) fn line_is_warning(line: &str, exit_code: Option<i32>) -> bool {
    if line_is_error(line, exit_code) {
        return false;
    }
    let lower = line.trim().to_ascii_lowercase();
    lower.starts_with("warning") || lower.contains("warning:")
}

/// Who a job line is about and what became of it. A background search or read
/// says so; any other job goes by its name.
pub(super) fn caption(card: &NoticeCard, superseded: bool, live: bool) -> (Option<String>, String) {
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
pub(super) fn failure_note(card: &NoticeCard) -> Option<String> {
    let highlights = card.highlights();
    highlights
        .iter()
        .find(|line| line_is_error(line, card.exit_code))
        .cloned()
        .or_else(|| card.hint.clone())
        .or_else(|| highlights.into_iter().next())
}

/// Commands and output, on the one surface code has in a detail.
pub(super) fn code_block(selector: String, failed: bool) -> Div {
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
    /// A note written by someone: an advisor, a reminder, a plain message.
    /// It shares the job card's elevated surface and state language, with a
    /// quiet disclosure when the body runs longer than the preview.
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
        let glyph = match card.status {
            NoticeStatus::Failed | NoticeStatus::Warning => "alert-circle",
            NoticeStatus::Running => "loader",
            NoticeStatus::Completed => "check",
            NoticeStatus::Cancelled => "minus",
            _ if card.kind == native_code_core::transcript::NoticeKind::Advisor => "ai-idea",
            _ => "note",
        };
        let label = if open { "Show less" } else { "Show more" };
        let surface =
            super::job_card::surface((card.status == NoticeStatus::Failed).then(|| state.tone()));
        surface
            .id(("note-card", start))
            .debug_selector(move || format!("note-{start}"))
            .role(Role::Group)
            .aria_label(aria)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(26.))
                            .mt(px(1.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(if weight.is_some() {
                                state.tone().opacity(0.26)
                            } else {
                                content(0.1)
                            })
                            .bg(if weight.is_some() {
                                state.tone().opacity(if is_light() { 0.06 } else { 0.1 })
                            } else {
                                content(0.055)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(glyph, 13.).text_color(if weight.is_some() {
                                state.tone()
                            } else {
                                content(0.68)
                            })),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .debug_selector(move || format!("note-title-{start}"))
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .line_height(px(18.))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(content(0.92))
                                            .child(card.title.clone()),
                                    )
                                    .when_some(weight, |d, weight| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .h(px(18.))
                                                .px(px(7.))
                                                .rounded_full()
                                                .bg(state.tone().opacity(0.14))
                                                .flex()
                                                .items_center()
                                                .text_size(px(11.))
                                                .line_height(px(16.))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .text_color(state.tone())
                                                .child(weight),
                                        )
                                    }),
                            )
                            .when(!card.detail.trim().is_empty(), |d| {
                                d.child(
                                    div()
                                        .debug_selector(move || format!("note-body-{start}"))
                                        .min_w_0()
                                        .when(!open, |d| d.max_h(px(58.)).overflow_hidden())
                                        .text_size(px(13.))
                                        .line_height(px(19.5))
                                        .text_color(content(0.74))
                                        .child(card.detail.clone()),
                                )
                            })
                            .when(long, |d| {
                                d.child(
                                    div()
                                        .id(("note-expand", start))
                                        .debug_selector(move || format!("note-expand-{start}"))
                                        .role(Role::Button)
                                        .aria_expanded(open)
                                        .aria_label(label)
                                        .focusable()
                                        .tab_stop(true)
                                        .focus_visible(|style| {
                                            style.shadow(vec![
                                                crate::primitives::focus_ring_shadow(),
                                            ])
                                        })
                                        .cursor_pointer()
                                        .mt(px(1.))
                                        .ml(px(-6.))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .text_size(px(12.))
                                        .line_height(px(17.))
                                        .text_color(content(0.58))
                                        .hover(|style| {
                                            style.bg(content(0.06)).text_color(content(0.92))
                                        })
                                        .child(
                                            icon(
                                                if open { "chevron-up" } else { "chevron-down" },
                                                12.,
                                            )
                                            .text_color(content(0.52)),
                                        )
                                        .child(label)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle(start, cx)
                                        })),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status;
    use gpui::Hsla;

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
