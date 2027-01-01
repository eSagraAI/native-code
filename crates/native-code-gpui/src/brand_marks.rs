//! The logos of connected apps, shared by the connector catalog and the chat.
//!
//! Each app id maps to one vector in `assets/connectors/` (sources and
//! licences in `docs/ATTRIBUTION.md`). An app without a logo, such as one from
//! the remote catalog, shows its initials instead.
use crate::theme::content;
use gpui::{AnyElement, FontWeight, div, img, prelude::*, px, svg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Paint {
    /// The logo's own colours, legible on both themes.
    Own,
    /// A one-colour logo whose brand draws it in the surface's ink, because
    /// its near-black would vanish on a dark theme.
    Ink,
}

pub(crate) fn asset(app_id: &str) -> Option<(&'static str, Paint)> {
    Some(match app_id {
        "github" => ("connectors/github.svg", Paint::Ink),
        "notion" => ("connectors/notion.svg", Paint::Ink),
        "vercel" => ("connectors/vercel.svg", Paint::Ink),
        "cloudflare" => ("connectors/cloudflare.svg", Paint::Ink),
        "linear" => ("connectors/linear.svg", Paint::Ink),
        "sentry" => ("connectors/sentry.svg", Paint::Ink),
        "zendesk" => ("connectors/zendesk.svg", Paint::Ink),
        "intercom" => ("connectors/intercom.svg", Paint::Ink),
        "gmail" => ("connectors/gmail.svg", Paint::Own),
        "googlecalendar" => ("connectors/googlecalendar.svg", Paint::Own),
        "googledrive" => ("connectors/googledrive.svg", Paint::Own),
        "googledocs" => ("connectors/googledocs.svg", Paint::Own),
        "googlesheets" => ("connectors/googlesheets.svg", Paint::Own),
        "google_workspace" => ("connectors/google_workspace.svg", Paint::Own),
        "slack" => ("connectors/slack.svg", Paint::Own),
        "microsoft_365" => ("connectors/microsoft_365.svg", Paint::Own),
        "microsoft_teams" => ("connectors/microsoft_teams.svg", Paint::Own),
        "outlook" => ("connectors/outlook.svg", Paint::Own),
        "discord" => ("connectors/discord.svg", Paint::Own),
        "jira" => ("connectors/jira.svg", Paint::Own),
        "trello" => ("connectors/trello.svg", Paint::Own),
        "asana" => ("connectors/asana.svg", Paint::Own),
        "clickup" => ("connectors/clickup.svg", Paint::Own),
        "figma" => ("connectors/figma.svg", Paint::Own),
        "dropbox" => ("connectors/dropbox.svg", Paint::Own),
        "box" => ("connectors/box.svg", Paint::Own),
        "stripe" => ("connectors/stripe.svg", Paint::Own),
        "paypal" => ("connectors/paypal.svg", Paint::Own),
        "quickbooks" => ("connectors/quickbooks.svg", Paint::Own),
        "hubspot" => ("connectors/hubspot.svg", Paint::Own),
        "salesforce" => ("connectors/salesforce.svg", Paint::Own),
        "zoom" => ("connectors/zoom.svg", Paint::Own),
        "confluence" => ("connectors/confluence.svg", Paint::Own),
        "bitbucket" => ("connectors/bitbucket.svg", Paint::Own),
        "gitlab" => ("connectors/gitlab.svg", Paint::Own),
        "gitea" => ("connectors/gitea.svg", Paint::Own),
        "azuredevops" => ("connectors/azuredevops.svg", Paint::Own),
        "supabase" => ("connectors/supabase.svg", Paint::Own),
        "todoist" => ("connectors/todoist.svg", Paint::Own),
        "airtable" => ("connectors/airtable.svg", Paint::Own),
        "calendly" => ("connectors/calendly.svg", Paint::Own),
        _ => return None,
    })
}

/// Up to two initials for an app without a logo.
fn initials(monogram: &str) -> String {
    let letters: String = monogram
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect();
    if letters.is_empty() {
        "?".into()
    } else {
        letters
    }
}

/// An app's logo in a `side` square, bare so the caller owns the surface.
pub(crate) fn mark(app_id: &str, monogram: &str, side: f32) -> AnyElement {
    match asset(app_id) {
        Some((path, Paint::Ink)) => svg()
            .path(path)
            .size(px(side))
            .flex_shrink_0()
            .text_color(content(0.95))
            .into_any_element(),
        Some((path, Paint::Own)) => img(path).size(px(side)).flex_shrink_0().into_any_element(),
        None => div()
            .size(px(side))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(side * 0.28))
            .bg(content(0.08))
            .text_size(px(side * 0.46))
            .line_height(px(side))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(content(0.78))
            .child(initials(monogram))
            .into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource;

    #[test]
    fn every_connector_the_app_knows_has_its_logo_in_the_binary() {
        let catalog = native_code_core::connectors::CATALOG
            .iter()
            .map(|app| app.id);
        for id in catalog.chain(native_code_core::tool::connector_app_ids()) {
            let (path, paint) = asset(id).unwrap_or_else(|| panic!("{id} has no logo"));
            let bytes = crate::assets::Assets
                .load(path)
                .unwrap()
                .unwrap_or_else(|| panic!("{path} is not embedded"));
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(
                text.contains(r#"width="24" height="24" viewBox="#),
                "{path} must rasterize at the size it is shown"
            );
            assert_eq!(
                text.contains("currentColor"),
                paint == Paint::Ink,
                "{path} and its paint disagree"
            );
        }
    }

    #[test]
    fn unknown_apps_show_their_initials() {
        assert_eq!(asset("acmecrm"), None);
        assert_eq!(initials("AC"), "AC");
        assert_eq!(initials("future app"), "FU");
        assert_eq!(initials(" - "), "?");
    }
}
