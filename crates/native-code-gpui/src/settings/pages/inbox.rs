use crate::{
    settings::{
        SettingsEvent, SettingsView,
        widgets::{help, mark, secondary_button, status_badge},
    },
    theme::*,
};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
/// (id, name, what it brings, its icon, what connecting takes).
const PROVIDERS: [(&str, &str, &str, &str, &str); 6] = [
    (
        "github",
        "GitHub",
        "Pull requests, reviews and issues",
        "inbox-github",
        "Install `gh`, run `gh auth login`, then check again.",
    ),
    (
        "gitlab",
        "GitLab",
        "Merge requests",
        "inbox-gitlab",
        "Needs a personal access token, stored on this PC.",
    ),
    (
        "gitea",
        "Gitea",
        "Issues and pull requests",
        "inbox-gitea",
        "Needs a Gitea URL and an access token, stored on this PC.",
    ),
    (
        "azuredevops",
        "Azure DevOps",
        "Pull requests and work items",
        "inbox-azuredevops",
        "Needs a personal access token, stored on this PC.",
    ),
    (
        "jira",
        "Jira",
        "Jira Cloud issues",
        "inbox-jira",
        "Needs your site, email and API token.",
    ),
    (
        "linear",
        "Linear",
        "Assigned issues",
        "inbox-linear",
        "Needs a personal API key, stored on this PC.",
    ),
];
impl SettingsView {
    pub(super) fn inbox_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows =
            PROVIDERS
                .into_iter()
                .enumerate()
                .map(|(ix, (id, name, brings, glyph, needs))| {
                    let state = self.ctx.inbox_connections.get(id).cloned();
                    let connected = state.as_ref().is_some_and(|(on, _)| *on);
                    // Connected, the provider says as whom; otherwise what it is for.
                    let (description, checking) = match state {
                        // "Connected" is the badge's to say.
                        Some((true, label)) if label != "Connected" => (label, false),
                        Some((true, _)) => (brings.to_owned(), false),
                        Some((false, _)) => (brings.to_owned(), false),
                        None => (brings.to_owned(), true),
                    };
                    let mut controls = Vec::new();
                    if checking {
                        controls.push(status_badge("Checking", content(0.5), false));
                    } else if connected {
                        controls.push(status_badge("Connected", status_ok(), false));
                    }
                    controls.push(
                        secondary_button(
                            SharedString::from(format!("connect-{id}")),
                            match (id, connected) {
                                ("github", _) => "Check again",
                                (_, true) => "Manage",
                                _ => "Connect",
                            },
                            false,
                            false,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::ManageInboxProvider(id.into()))
                        }))
                        .into_any_element(),
                    );
                    div()
                        .relative()
                        .child(self.reveal_probe(id))
                        .when(self.flashing(Some(id)), |d| d.bg(content(0.06)))
                        .child(self.row_with(
                            None,
                            ix == 0,
                            Some(mark(icon(glyph, 17.)).into_any_element()),
                            div().flex().items_center().gap(px(5.)).child(name).when(
                                !connected,
                                |d| {
                                    // Two providers explain the same need.
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("needs-{id}")))
                                            .child(help(needs)),
                                    )
                                },
                            ),
                            Some(description.into()),
                            controls,
                        ))
                        .into_any_element()
                })
                .collect();
        vec![
            self.group(None, true, "Services", None, None, rows),
            self.project_notification_settings(cx),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitea_is_listed_beside_the_other_inbox_services() {
        let (_, name, brings, glyph, needs) = PROVIDERS
            .into_iter()
            .find(|(id, ..)| *id == "gitea")
            .expect("Gitea should be offered");
        assert_eq!(name, "Gitea");
        assert_eq!(brings, "Issues and pull requests");
        assert_eq!(glyph, "inbox-gitea");
        assert_eq!(
            needs,
            "Needs a Gitea URL and an access token, stored on this PC."
        );
    }
}
