//! Self-contained brand marks for connector tools in the chat.
//!
//! The shared `assets/connectors/*` catalog belongs to Settings; the
//! transcript keeps its own tiny asset table (using already-registered
//! assets) plus a neutral monogram fallback so unknown apps still read well.
use crate::theme::{content, icon, is_light};
use gpui::{AnyElement, FontWeight, div, prelude::*, px, rgb};

/// Existing app assets already registered in `assets.rs`. Never add paths
/// here that are not in the asset source.
pub(super) fn asset(app_id: &str) -> Option<&'static str> {
    Some(match app_id {
        "github" => "inbox-github",
        "linear" => "inbox-linear",
        "jira" => "inbox-jira",
        "gitlab" => "inbox-gitlab",
        "azuredevops" => "inbox-azuredevops",
        "gmail" | "outlook" | "microsoft_365" => "mail",
        "notion" | "googledocs" => "note",
        "googledrive" | "dropbox" | "box" => "folder",
        "googlecalendar" | "calendly" => "clock",
        "slack" | "discord" | "microsoft_teams" => "message-multiple",
        "google_workspace" => "share",
        "supabase" => "zap",
        "stripe" | "paypal" | "quickbooks" => "response-metrics",
        "sentry" => "alert-circle",
        "todoist" | "asana" | "clickup" | "trello" => "check-circle",
        "figma" => "palette",
        "hubspot" | "salesforce" | "zendesk" | "intercom" => "share",
        "zoom" => "globe",
        "confluence" | "bitbucket" | "vercel" | "airtable" => "app-window",
        _ => return None,
    })
}

pub(super) fn monogram_for(app_id: &str, fallback: &str) -> String {
    let fallback: String = fallback
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .take(2)
        .collect::<String>()
        .to_ascii_uppercase();
    if !fallback.is_empty() {
        return fallback;
    }
    let derived: String = app_id
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .take(2)
        .collect::<String>()
        .to_ascii_uppercase();
    if derived.is_empty() {
        "AP".into()
    } else {
        derived
    }
}

pub(super) fn tile(
    app_id: &str,
    monogram: &str,
    accent: u32,
    size: f32,
    neutral: bool,
) -> AnyElement {
    let tint: gpui::Hsla = if neutral {
        content(0.55)
    } else {
        rgb(accent).into()
    };
    let tile = div()
        .size(px(size))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(tint.opacity(if neutral { 0.18 } else { 0.32 }))
        .bg(tint.opacity(if is_light() { 0.11 } else { 0.15 }));
    if let Some(asset) = asset(app_id) {
        tile.child(
            icon(asset, size * 0.58)
                .text_color(if neutral { content(0.7) } else { tint })
                .flex_shrink_0(),
        )
        .into_any_element()
    } else {
        tile.child(
            div()
                .text_size(px(if monogram.chars().count() > 1 {
                    size * 0.34
                } else {
                    size * 0.46
                }))
                .line_height(px(size))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(crate::right_panel::tabular())
                .text_color(if neutral { content(0.75) } else { tint })
                .child(monogram.to_owned()),
        )
        .into_any_element()
    }
}

pub(super) fn is_neutral(app_id: &str) -> bool {
    asset(app_id).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_apps_have_marks_and_unknown_apps_use_a_neutral_monogram() {
        assert_eq!(asset("gmail"), Some("mail"));
        assert_eq!(asset("github"), Some("inbox-github"));
        assert_eq!(asset("slack"), Some("message-multiple"));
        assert_eq!(asset("something_unknown"), None);
        assert!(is_neutral("something_unknown"));
        assert_eq!(monogram_for("something_unknown", ""), "SO");
        assert_eq!(monogram_for("acme", "AC"), "AC");
        assert_eq!(monogram_for("", ""), "AP");
    }
}
