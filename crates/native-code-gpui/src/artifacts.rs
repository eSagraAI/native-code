//! Native Claude-style Artifacts: chat cards, previews and the thread gallery
//! and viewer. Content lives in the local store; cards and the viewer read it
//! by stable artifact id.
mod body;
pub(crate) mod card;
pub(crate) mod viewer;

pub(crate) use body::{ArtifactBody, BodyMode};
pub(crate) use viewer::Artifacts;

use crate::theme::*;
use gpui::{Hsla, div, prelude::*, px, rgb};
use native_code_core::artifacts::ArtifactKind;

/// Tone per artifact kind, with AA contrast in light and dark themes.
/// The strictly monochrome default reads every kind as quiet ink — the
/// glyph and the label carry the type, not a hue; opt-in color palettes
/// keep the per-kind hues.
pub(crate) fn kind_tone(kind: ArtifactKind) -> Hsla {
    if accent_is_neutral() {
        return content(0.75);
    }
    let light = is_light();
    match kind {
        ArtifactKind::Document => accent_text(),
        ArtifactKind::Code => {
            if light {
                rgb(0x8a5a00).into()
            } else {
                rgb(0xfbbf24).into()
            }
        }
        ArtifactKind::Mermaid => {
            if light {
                rgb(0x0f7a56).into()
            } else {
                rgb(0x4ade80).into()
            }
        }
        ArtifactKind::Visual => {
            if light {
                rgb(0x6d28d9).into()
            } else {
                rgb(0xc4b5fd).into()
            }
        }
        ArtifactKind::Image => {
            if light {
                rgb(0xa21caf).into()
            } else {
                rgb(0xf0abfc).into()
            }
        }
    }
}

pub(crate) fn kind_icon(kind: ArtifactKind) -> &'static str {
    match kind {
        ArtifactKind::Document => "file",
        ArtifactKind::Code => "file-script",
        ArtifactKind::Mermaid => "chart-square",
        ArtifactKind::Visual => "command-visualize",
        ArtifactKind::Image => "image-add",
    }
}

/// Short relative timestamp for cards and list rows.
pub(crate) fn relative_time(at: u64) -> String {
    let now = native_code_core::time::now_ms();
    let seconds = now.saturating_sub(at) / 1000;
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        86400..604800 => format!("{}d", seconds / 86400),
        _ => chrono::DateTime::from_timestamp_millis(at.min(i64::MAX as u64) as i64)
            .map(|date| date.format("%b %-d").to_string())
            .unwrap_or_default(),
    }
}

/// A compact semantic chip shared by the card and the viewer.
pub(crate) fn chip(label: impl Into<String>, color: Hsla) -> gpui::Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(7.))
        .py(px(2.))
        .rounded_full()
        .bg(color.opacity(if is_light() { 0.1 } else { 0.16 }))
        .text_size(px(11.))
        .line_height(px(14.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(color)
        .child(div().size(px(5.)).rounded_full().bg(color))
        .child(label.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: gpui::Rgba) -> f32 {
        let channel = |value: f32| {
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
    }

    fn contrast(foreground: Hsla, background: gpui::Rgba) -> f32 {
        let mut foreground: gpui::Rgba = foreground.into();
        foreground.a = 1.;
        let (a, b) = (luminance(foreground), luminance(background));
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn artifact_kind_tones_meet_wcag_aa_in_dark_and_light_themes() {
        for theme in ["dark", "light"] {
            let preferences = crate::settings::Preferences {
                theme: theme.into(),
                ..Default::default()
            };
            crate::theme::configure(&preferences, false);
            let background = crate::theme::pane_fill();
            for kind in ArtifactKind::ALL {
                let mut background: gpui::Rgba = background.into();
                background.a = 1.;
                let ratio = contrast(kind_tone(kind), background);
                assert!(
                    ratio >= 4.5,
                    "{theme} {kind:?} tone contrast {ratio:.2} is below AA"
                );
            }
        }
    }
}
