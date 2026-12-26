use crate::{
    settings::{
        ArchivedSession, SettingsEvent, SettingsView,
        widgets::{Choice, empty, secondary_button},
    },
    theme::*,
};
use gpui::{AnyElement, Context, Role, SharedString, div, prelude::*, px};

/// The height of one archived conversation in its list.
const ROW: f32 = 46.;

impl SettingsView {
    pub(super) fn archive_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let show = self.toggle_row(
            "show-archived",
            true,
            "Show archived in the sidebar",
            None,
            self.prefs.show_archived,
            cx,
            |p, on| p.show_archived = on,
        );
        let mut page = vec![self.lead(vec![show])];
        if !self.ctx.archived_projects.is_empty() {
            let projects = self
                .ctx
                .archived_projects
                .iter()
                .enumerate()
                .map(|(ix, (path, label))| {
                    let (unarchive, delete) = (path.clone(), path.clone());
                    let controls = vec![
                        secondary_button(
                            SharedString::from(format!("unarchive-project-{ix}")),
                            "Unarchive",
                            false,
                            false,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::UnarchiveProject(unarchive.clone()))
                        }))
                        .into_any_element(),
                        self.more_menu(
                            SharedString::from(format!("archived-project-more-{ix}")),
                            format!("More for {label}"),
                            false,
                            vec![
                                Choice::new(
                                    "delete-project",
                                    "Delete…",
                                    "trash",
                                    move |_, _, cx| {
                                        cx.emit(SettingsEvent::DeleteProject(delete.clone()))
                                    },
                                )
                                .danger(),
                            ],
                            cx,
                        ),
                    ];
                    self.row(
                        None,
                        ix == 0,
                        label.clone(),
                        Some(path.clone().into()),
                        controls,
                    )
                })
                .collect();
            page.push(self.group(None, false, "Projects", None, None, projects));
        }
        let sessions = if self.ctx.cwd.is_empty() {
            empty("archive", "Open a project to see its archive", None, None).into_any_element()
        } else if self.ctx.archived.is_empty() {
            empty("archive", "Nothing archived here", None, None).into_any_element()
        } else {
            let archived = self.ctx.archived.clone();
            self.windowed_rows("archived-sessions", archived.len(), ROW, cx, |ix, cx| {
                self.archived_session(&archived[ix], cx)
            })
        };
        let title = if self.ctx.cwd.is_empty() {
            "Conversations".into()
        } else {
            format!("Conversations in {}", self.ctx.project_label)
        };
        page.push(self.group(
            None,
            false,
            SharedString::from(title),
            None,
            None,
            vec![sessions],
        ));
        page
    }

    fn archived_session(&self, session: &ArchivedSession, cx: &mut Context<Self>) -> AnyElement {
        let id = session.id;
        let date =
            chrono::DateTime::from_timestamp_millis(session.updated_at.min(i64::MAX as u64) as i64)
                .filter(|_| session.updated_at > 0)
                .map(|d| d.format("%b %-d").to_string())
                .unwrap_or_default();
        div()
            .h_full()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .child(provider_icon(&session.provider, 14.))
            .child(
                div()
                    .id(SharedString::from(format!("archived-session-{id}")))
                    .role(Role::Button)
                    .aria_label(session.title.clone())
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .rounded_md()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .text_size(px(13.))
                    .cursor_pointer()
                    .hover(|s| s.text_color(content(1.)))
                    .text_color(content(0.9))
                    .child(session.title.clone())
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::OpenSession(id))),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(content(0.4))
                    .child(date),
            )
            .child(
                secondary_button(
                    SharedString::from(format!("unarchive-{id}")),
                    "Unarchive",
                    false,
                    false,
                )
                .on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(SettingsEvent::Archive(id, false))),
                ),
            )
            .child(self.more_menu(
                SharedString::from(format!("archived-session-more-{id}")),
                format!("More for {}", session.title),
                false,
                vec![
                    Choice::new("delete-session", "Delete…", "trash", move |_, _, cx| {
                        cx.emit(SettingsEvent::Delete(id))
                    })
                    .danger(),
                ],
                cx,
            ))
            .into_any_element()
    }
}
