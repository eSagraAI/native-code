//! The Email view's render: three panes (folders, message list, reading
//! pane) that flex with the window, the rules panel, and the body renderer
//! that draws the core's `RenderDoc` with real typography. Links open in the
//! system browser; remote images stay blocked until the user asks for them.
use super::*;
use gpui::{
    AnyElement, Div, FontStyle, FontWeight, HighlightStyle, ImageSource, InteractiveText, Resource,
    Role, SharedString, Stateful, StrikethroughStyle, StyledText, UnderlineStyle, div, img,
    prelude::*, px,
};
use native_code_core::email::{AvatarKind, RenderBlock, RenderDoc, RenderInline};
use std::ops::Range;

/// Draws a sender avatar: the cached photo when one exists, otherwise the
/// generated initials over a deterministic monochrome fill. `size` is the
/// circle diameter in px.
fn avatar_element(avatar: Option<&Avatar>, name: &str, address: &str, size: f32) -> AnyElement {
    let diameter = px(size);
    match avatar.map(|a| &a.kind) {
        Some(AvatarKind::Photo(path)) => img(ImageSource::Resource(Resource::Path(
            std::path::PathBuf::from(path).into(),
        )))
        .size(diameter)
        .rounded_full()
        .object_fit(gpui::ObjectFit::Cover)
        .into_any_element(),
        Some(AvatarKind::Generated {
            initials,
            lightness,
            hue,
        }) => {
            // Monochrome fill: the hash picks a grey step; the hue tint is
            // clamped to a barely-perceptible saturation so the dark theme
            // stays strictly black/grey/white.
            let saturation = 0.04;
            let fill = gpui::hsla(hue / 360.0, saturation, *lightness, 1.0);
            let text_color = if *lightness > 0.22 {
                content(0.9)
            } else {
                content(0.75)
            };
            div()
                .size(diameter)
                .flex_shrink_0()
                .rounded_full()
                .bg(fill)
                .border_1()
                .border_color(content(0.12))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(size * 0.40))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_color)
                .child(initials.clone())
                .into_any_element()
        }
        None => {
            // No resolved avatar yet: neutral placeholder with the initial.
            div()
                .size(diameter)
                .flex_shrink_0()
                .rounded_full()
                .bg(content(0.08))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(size * 0.40))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.5))
                .child(model::initial(name, address))
                .into_any_element()
        }
    }
}

impl gpui::Render for Email {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = self.body(window, cx);
        let compose = self
            .compose
            .is_some()
            .then(|| compose::compose_view(self, cx));
        div()
            .id("email-view")
            .debug_selector(|| "email-view".into())
            .role(Role::Group)
            .aria_label("Email")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.on_key(event, window, cx)
            }))
            .child(body)
            .when_some(compose, |d, compose| d.child(compose))
    }
}

/// A small toolbar button with an icon and a label.
fn tool_button(
    id: impl Into<SharedString>,
    label: &'static str,
    glyph: &'static str,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .h(px(26.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded(px(6.))
        .text_size(px(12.))
        .text_color(content(0.7))
        .cursor_pointer()
        .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
        .child(icon(glyph, 13.))
        .child(label)
}

/// A sidebar row: icon, label and an optional trailing badge.
fn sidebar_row(
    id: SharedString,
    label: String,
    glyph: &'static str,
    selected: bool,
    badge: Option<String>,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_selected(selected)
        .w_full()
        .h(px(30.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(content(if selected { 1. } else { 0.65 }))
        .when(selected, |d| d.bg(content(0.09)))
        .cursor_pointer()
        .hover(|s| s.bg(content(0.06)))
        .child(icon(glyph, 14.).text_color(content(if selected { 0.8 } else { 0.4 })))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when_some(badge, |d, badge| {
            d.child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.45))
                    .child(badge),
            )
        })
}

fn caption(text: &'static str) -> Div {
    div()
        .px(px(8.))
        .pt(px(12.))
        .pb(px(4.))
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(content(0.4))
        .child(text)
}

/// A centered empty state with an icon, a title and an optional hint.
fn empty_state(
    icon_glyph: &'static str,
    title: impl Into<SharedString>,
    hint: Option<&'static str>,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .p(px(24.))
        .child(
            div()
                .size(px(40.))
                .rounded_full()
                .bg(content(0.05))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(icon_glyph, 18.).text_color(content(0.3))),
        )
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(content(0.55))
                .child(title.into()),
        )
        .when_some(hint, |d, hint| {
            d.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.35))
                    .text_center()
                    .max_w(px(280.))
                    .child(hint),
            )
        })
        .into_any_element()
}

/// A skeleton row that pulses while the message list loads.
fn skeleton_row() -> AnyElement {
    div()
        .w_full()
        .px(px(12.))
        .py(px(10.))
        .flex()
        .items_start()
        .gap(px(10.))
        .border_b_1()
        .border_color(content(0.04))
        .child(div().size(px(32.)).rounded_full().bg(content(0.06)))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(6.))
                .pt(px(2.))
                .child(
                    div()
                        .h(px(12.))
                        .w(px(140.))
                        .rounded(px(4.))
                        .bg(content(0.06)),
                )
                .child(div().h(px(10.)).w_full().rounded(px(4.)).bg(content(0.04)))
                .child(
                    div()
                        .h(px(10.))
                        .w(px(200.))
                        .rounded(px(4.))
                        .bg(content(0.04)),
                ),
        )
        .into_any_element()
}

impl Email {
    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let sidebar = self.sidebar(cx);
        // The rules entry replaces the list and reading panes with one panel.
        let rest = if self.selection == Selection::Rules {
            let rules = self.rules_panel(cx);
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(rules)
                .into_any_element()
        } else {
            let list = self.message_list(cx);
            let reading = self.reading_pane(window, cx);
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .child(list)
                .child(div().flex_1().min_w_0().min_h_0().child(reading))
                .into_any_element()
        };
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .child(sidebar)
            .child(rest)
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .px(px(12.))
                        .py(px(6.))
                        .bg(pane_fill())
                        .border_t_1()
                        .border_color(content(0.08))
                        .text_size(px(12.))
                        .text_color(status_fail())
                        .child(error),
                )
            })
            .when_some(self.notice.clone(), |d, notice| {
                d.child(
                    div()
                        .id("email-notice")
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .px(px(12.))
                        .py(px(6.))
                        .bg(pane_fill())
                        .border_t_1()
                        .border_color(content(0.08))
                        .text_size(px(12.))
                        .text_color(status_ok())
                        .child(notice)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        // Account selector and the compose / refresh actions.
        let accounts_row = div()
            .flex()
            .gap(px(4.))
            .children(self.accounts.iter().map(|status| {
                let id = status.account.id.clone();
                let selected = self.account_id.as_deref() == Some(id.as_str());
                let label = if status.account.name.is_empty() {
                    status.account.address.clone()
                } else {
                    status.account.name.clone()
                };
                div()
                    .id(SharedString::from(format!("email-account-{id}")))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_selected(selected)
                    .max_w(px(120.))
                    .h(px(24.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(6.))
                    .text_size(px(11.))
                    .text_color(content(if selected { 1. } else { 0.55 }))
                    .when(selected, |d| d.bg(content(0.1)))
                    .cursor_pointer()
                    .hover(|s| s.bg(content(0.06)))
                    .child(div().min_w_0().truncate().child(label))
                    .when(status.unread_total > 0, |d| {
                        d.child(
                            div()
                                .text_size(px(10.))
                                .text_color(accent_color())
                                .child(status.unread_total.to_string()),
                        )
                    })
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.select_account(id.clone(), cx)),
                    )
            }));
        let actions_row = div()
            .flex()
            .gap(px(6.))
            .child(
                tool_button("email-new-message", "New message", "pencil-edit")
                    .flex_1()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, cx| this.new_message(cx))),
            )
            .child(
                div()
                    .id("email-refresh")
                    .role(Role::Button)
                    .aria_label(if self.syncing {
                        "Syncing…"
                    } else {
                        "Refresh"
                    })
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .text_color(content(0.6))
                    .when(!self.syncing, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
                    })
                    .when(self.syncing, |d| d.opacity(0.5))
                    .child(icon("refresh-cw", 14.))
                    .on_click(cx.listener(|this, _, _, cx| this.sync(cx))),
            );
        rows.push(
            div()
                .px(px(8.))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(accounts_row)
                .child(actions_row)
                .into_any_element(),
        );
        if self.accounts.is_empty() && self.loaded {
            rows.push(
                div()
                    .debug_selector(|| "email-empty-accounts".into())
                    .px(px(8.))
                    .pb(px(6.))
                    .child(
                        crate::primitives::EmptyState::new(
                            "mail",
                            "No email accounts",
                            "Add an account in Settings → Email to read and send mail.",
                        )
                        .compact()
                        .action(
                            crate::primitives::action_button(
                                "email-sidebar-settings",
                                "Open settings",
                                false,
                                cx.listener(|_, _, _, cx| cx.emit(Event::OpenSettings)),
                            )
                            .debug_selector(|| "email-empty-open-settings".into()),
                        )
                        .build(),
                    )
                    .into_any_element(),
            );
        }
        // Smart entries.
        rows.push(caption("Favorites").into_any_element());
        for smart in SmartFolder::ALL {
            let selection = Selection::Smart(smart);
            let selected = self.selection == selection;
            // Folder-backed entries show their unread counter.
            let badge = smart.special().and_then(|special| {
                self.folders
                    .iter()
                    .find(|folder| folder.special == special)
                    .and_then(|folder| (folder.unread > 0).then(|| folder.unread.to_string()))
            });
            rows.push(
                sidebar_row(
                    SharedString::from(format!("email-folder-{}", smart.label())),
                    smart.label().to_owned(),
                    smart.icon(),
                    selected,
                    badge,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.select_folder(selection, cx)))
                .into_any_element(),
            );
        }
        // The account's own folders, without the ones the smart entries cover.
        let custom: Vec<_> = self
            .folders
            .iter()
            .filter(|folder| {
                matches!(
                    folder.special,
                    native_code_core::email::SpecialFolder::Custom
                        | native_code_core::email::SpecialFolder::Spam
                )
            })
            .cloned()
            .collect();
        if !custom.is_empty() {
            rows.push(caption("Folders").into_any_element());
            for folder in custom {
                let selection = Selection::Folder(folder.id);
                let selected = self.selection == selection;
                let badge = (folder.unread > 0).then(|| folder.unread.to_string());
                rows.push(
                    sidebar_row(
                        SharedString::from(format!("email-folder-{}", folder.id)),
                        folder.name.clone(),
                        "folder",
                        selected,
                        badge,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.select_folder(selection, cx)))
                    .into_any_element(),
                );
            }
        }
        rows.push(caption("Manage").into_any_element());
        rows.push(
            sidebar_row(
                SharedString::from("email-folder-rules"),
                "Rules".into(),
                "filter",
                self.selection == Selection::Rules,
                None,
            )
            .on_click(cx.listener(|this, _, _, cx| this.select_folder(Selection::Rules, cx)))
            .into_any_element(),
        );
        div()
            .w(px(208.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(content(0.07))
            .child(
                div()
                    .id("email-sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb(px(8.))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .into_any_element()
    }

    fn message_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let title = self.selection.label(&self.folders);
        let search = self.search.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        if self.loading && self.messages.is_empty() {
            for _ in 0..6 {
                rows.push(skeleton_row());
            }
        } else if self.messages.is_empty() {
            let has_query = !self.search.read(cx).content.trim().is_empty();
            let empty = if self.accounts.is_empty() {
                crate::primitives::EmptyState::new(
                    "mail",
                    "No email accounts yet",
                    "Connect an IMAP or SMTP account to read and send mail from Native Code.",
                )
                .compact()
                .action(
                    crate::primitives::action_button(
                        "email-empty-settings",
                        "Open Email settings",
                        true,
                        cx.listener(|_, _, _, cx| cx.emit(Event::OpenSettings)),
                    )
                    .debug_selector(|| "email-empty-action".into()),
                )
            } else if has_query {
                crate::primitives::EmptyState::new(
                    "search",
                    "No messages match",
                    "Try another search or clear the filter to see this folder.",
                )
                .compact()
                .action(
                    crate::primitives::action_button(
                        "email-empty-clear",
                        "Clear search",
                        true,
                        cx.listener(|this, _, _, cx| {
                            this.search
                                .update(cx, |input, cx| input.set_text(String::new(), cx));
                        }),
                    )
                    .debug_selector(|| "email-empty-action".into()),
                )
            } else {
                crate::primitives::EmptyState::new(
                    "inbox",
                    "No messages here",
                    "This folder is empty. Refresh to check for new mail.",
                )
                .compact()
                .action(
                    crate::primitives::action_button(
                        "email-empty-refresh",
                        "Refresh",
                        true,
                        cx.listener(|this, _, _, cx| this.refresh(cx)),
                    )
                    .debug_selector(|| "email-empty-action".into()),
                )
            };
            rows.push(
                div()
                    .debug_selector(|| "email-empty-list".into())
                    .px(px(8.))
                    .py(px(12.))
                    .child(empty.build())
                    .into_any_element(),
            );
        } else {
            for message in &self.messages {
                rows.push(self.message_row(message, cx));
            }
        }
        div()
            .w(px(320.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(content(0.07))
            .child(
                div()
                    .h(px(40.))
                    .px(px(12.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(content(0.07))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(self.messages.len().to_string()),
                    ),
            )
            .child(
                div().px(px(8.)).py(px(6.)).flex_shrink_0().child(
                    div()
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.03))
                        .child(search),
                ),
            )
            .child(
                div()
                    .id("email-message-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .into_any_element()
    }

    fn message_row(&self, message: &MessageSummary, cx: &mut Context<Self>) -> AnyElement {
        let id = message.id;
        let selected = self.selected == Some(id);
        let unread = message.is_unread();
        let sender = if message.from_name.trim().is_empty() {
            message.from_addr.clone()
        } else {
            message.from_name.clone()
        };
        let subject = if message.subject.trim().is_empty() {
            "(no subject)".to_owned()
        } else {
            message.subject.clone()
        };
        let avatar = self.avatar_cached(&message.from_addr);
        div()
            .id(SharedString::from(format!("email-message-{id}")))
            .role(Role::Button)
            .aria_label(format!("{sender}: {subject}"))
            .aria_selected(selected)
            .w_full()
            .px(px(12.))
            .py(px(10.))
            .flex()
            .items_start()
            .gap(px(10.))
            .border_b_1()
            .border_color(content(0.05))
            .when(selected, |d| d.bg(content(0.08)))
            .cursor_pointer()
            .hover(|s| s.bg(content(0.05)))
            .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
            .child(avatar_element(
                avatar.as_ref(),
                &message.from_name,
                &message.from_addr,
                32.,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(if unread {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(content(if unread { 1. } else { 0.7 }))
                                    .child(sender),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(content(0.4))
                                    .child(model::list_date(message.date_ms)),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .font_weight(if unread {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(content(if unread { 0.85 } else { 0.55 }))
                            .child(subject),
                    )
                    .when(!message.preview.is_empty(), |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .text_color(content(0.38))
                                .child(message.preview.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(5.))
                    .pt(px(2.))
                    .when(message.is_flagged(), |d| {
                        d.child(icon("star-filled", 12.).text_color(accent_color()))
                    })
                    .when(message.has_attachments, |d| {
                        d.child(icon("mono-attach", 12.).text_color(content(0.4)))
                    })
                    .when(unread, |d| {
                        d.child(div().size(px(7.)).rounded_full().bg(accent_color()))
                    }),
            )
            .into_any_element()
    }

    fn reading_pane(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.selection == Selection::Rules {
            return self.rules_panel(cx);
        }
        if self.detail_loading && self.detail.is_none() {
            return empty_state("mail", "Loading message…", None);
        }
        let Some(detail) = self.detail.clone() else {
            return empty_state(
                "message-square",
                "Select a message to read.",
                Some("Pick a message from the list, or press j/k to move."),
            );
        };
        let id = detail.summary.id;
        let show_images = self.show_images.contains(&id);
        let images_loading = self.images_loading.contains(&id);
        let summary = detail.summary.clone();
        let sender = if summary.from_name.trim().is_empty() {
            summary.from_addr.clone()
        } else {
            format!("{} <{}>", summary.from_name, summary.from_addr)
        };
        let mut body_rows: Vec<AnyElement> = Vec::new();
        if self.body_loading {
            body_rows.push(empty_state("refresh-cw", "Downloading the message…", None));
        } else if let Some(doc) = &detail.body_doc {
            body_rows.extend(render_doc(doc, show_images, id));
        } else if let Some(text) = &detail.body_text {
            body_rows.push(
                div()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(content(0.85))
                    .whitespace_normal()
                    .child(text.clone())
                    .into_any_element(),
            );
        } else {
            body_rows.push(empty_state("file", "This message has no body.", None));
        }
        let header_avatar = self.avatar_cached(&summary.from_addr);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                // Header: subject, sender, date and the action toolbar.
                div()
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(10.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(content(0.07))
                    .child(
                        div()
                            .text_size(px(17.))
                            .line_height(px(24.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(1.))
                            .child(if summary.subject.trim().is_empty() {
                                "(no subject)".to_owned()
                            } else {
                                summary.subject.clone()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(avatar_element(
                                header_avatar.as_ref(),
                                &summary.from_name,
                                &summary.from_addr,
                                36.,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(content(0.9))
                                            .child(sender),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(content(0.45))
                                            .child(format!("To: {}", summary.to_addrs.join(", "))),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(content(0.45))
                                    .child(model::full_date(summary.date_ms)),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                tool_button("email-reply", "Reply", "undo")
                                    .on_click(cx.listener(|this, _, _, cx| this.reply(false, cx))),
                            )
                            .child(
                                tool_button("email-reply-all", "Reply all", "message-multiple")
                                    .on_click(cx.listener(|this, _, _, cx| this.reply(true, cx))),
                            )
                            .child(
                                tool_button("email-forward", "Forward", "share")
                                    .on_click(cx.listener(|this, _, _, cx| this.forward(cx))),
                            )
                            .child(div().w(px(8.)))
                            .child(
                                tool_button(
                                    "email-star",
                                    if summary.is_flagged() {
                                        "Unstar"
                                    } else {
                                        "Star"
                                    },
                                    if summary.is_flagged() {
                                        "star-filled"
                                    } else {
                                        "star"
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_flagged(cx))),
                            )
                            .child(
                                tool_button("email-archive", "Archive", "archive")
                                    .on_click(cx.listener(|this, _, _, cx| this.archive(cx))),
                            )
                            .child(
                                tool_button("email-trash", "Trash", "trash")
                                    .on_click(cx.listener(|this, _, _, cx| this.trash(cx))),
                            )
                            .child(
                                tool_button(
                                    "email-unread",
                                    if summary.is_unread() {
                                        "Mark read"
                                    } else {
                                        "Mark unread"
                                    },
                                    "circle-dot",
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_unread(cx))),
                            )
                            .child(tool_button("email-move", "Move", "folder").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.move_menu_open = !this.move_menu_open;
                                    cx.notify();
                                }),
                            ))
                            .when(
                                self.selection == Selection::Smart(SmartFolder::Trash),
                                |d| {
                                    d.child(
                                        tool_button("email-delete", "Delete", "x").on_click(
                                            cx.listener(|this, _, _, cx| this.delete(cx)),
                                        ),
                                    )
                                },
                            ),
                    ),
            )
            .child(
                div()
                    .id("email-reading-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.read_scroll)
                    .child(
                        div()
                            .px(px(20.))
                            .py(px(14.))
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            // Attachments.
                            .when(!detail.attachments.is_empty(), |d| {
                                d.child(div().flex().flex_wrap().gap(px(6.)).children(
                                    detail.attachments.iter().map(|attachment| {
                                        let attachment_id = attachment.id;
                                        let label = format!(
                                            "{} · {}",
                                            attachment.filename,
                                            model::size_label(attachment.size)
                                        );
                                        div()
                                            .id(SharedString::from(format!(
                                                "email-attachment-{attachment_id}"
                                            )))
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .rounded(px(6.))
                                            .border_1()
                                            .border_color(content(0.1))
                                            .px(px(8.))
                                            .py(px(4.))
                                            .text_size(px(12.))
                                            .text_color(content(0.7))
                                            .child(icon("file", 12.))
                                            .child(label)
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "email-attachment-download-{attachment_id}"
                                                    )))
                                                    .role(Role::Button)
                                                    .aria_label("Download attachment")
                                                    .text_color(content(0.45))
                                                    .cursor_pointer()
                                                    .hover(|s| s.text_color(content(1.)))
                                                    .child(icon(
                                                        if attachment.downloaded {
                                                            "check"
                                                        } else {
                                                            "browser-download"
                                                        },
                                                        12.,
                                                    ))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.download_attachment(
                                                                attachment_id,
                                                                cx,
                                                            )
                                                        },
                                                    )),
                                            )
                                    }),
                                ))
                            })
                            // Remote images stay blocked until asked for.
                            .when(detail.has_remote_images && !show_images, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .id("email-show-images")
                                                .role(Role::Button)
                                                .aria_label("Show images")
                                                .self_start()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(content(0.12))
                                                .px(px(10.))
                                                .py(px(5.))
                                                .text_size(px(12.))
                                                .text_color(content(0.7))
                                                .cursor_pointer()
                                                .hover(|s| s.bg(content(0.06)))
                                                .child(icon("eye", 13.))
                                                .child(if images_loading {
                                                    "Loading images…"
                                                } else {
                                                    "Show images"
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.show_remote_images(cx)
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("email-trust-sender")
                                                .role(Role::Button)
                                                .aria_label("Always show images from this sender")
                                                .self_start()
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .rounded(px(6.))
                                                .px(px(10.))
                                                .py(px(5.))
                                                .text_size(px(12.))
                                                .text_color(content(0.45))
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(content(0.06)).text_color(content(0.8))
                                                })
                                                .child(icon("shield", 13.))
                                                .child("Always for this sender")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.trust_sender_images(cx)
                                                })),
                                        ),
                                )
                            })
                            // When images are shown, offer a way to hide them again.
                            .when(detail.has_remote_images && show_images, |d| {
                                d.child(
                                    div()
                                        .id("email-hide-images")
                                        .role(Role::Button)
                                        .aria_label("Hide images")
                                        .self_start()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .rounded(px(6.))
                                        .px(px(10.))
                                        .py(px(5.))
                                        .text_size(px(12.))
                                        .text_color(content(0.45))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(content(0.06)).text_color(content(0.8)))
                                        .child(icon("bell-off", 13.))
                                        .child("Hide images")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.hide_remote_images(cx)
                                        })),
                                )
                            })
                            .when_some(self.detail_error.clone(), |d, error| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(status_fail())
                                        .child(error),
                                )
                            })
                            .children(body_rows),
                    ),
            )
            // The folder picker paints last so it floats over the body.
            .when(self.move_menu_open, |d| d.child(self.move_menu(cx)))
            .into_any_element()
    }

    /// The folder picker for the open message.
    fn move_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.detail.as_ref().map(|detail| detail.summary.folder_id);
        div()
            .id("email-move-menu")
            .absolute()
            .top(px(150.))
            .left(px(20.))
            .w(px(220.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .rounded(px(8.))
            .border_1()
            .border_color(content(0.12))
            .bg(floating_fill())
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(8.), black(0.3)).blur_radius(px(24.)),
            ])
            .py(px(4.))
            .flex()
            .flex_col()
            .children(self.folders.iter().map(|folder| {
                let id = folder.id;
                let disabled = Some(id) == current;
                div()
                    .id(SharedString::from(format!("email-move-{id}")))
                    .role(Role::Button)
                    .aria_label(folder.name.clone())
                    .px(px(10.))
                    .py(px(6.))
                    .text_size(px(12.))
                    .text_color(content(if disabled { 0.35 } else { 0.8 }))
                    .when(!disabled, |d| {
                        d.cursor_pointer().hover(|s| s.bg(content(0.07)))
                    })
                    .child(folder.name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !disabled {
                            this.move_to_folder(id, cx);
                        }
                    }))
            }))
            .into_any_element()
    }

    /// The rules list; editing lives in Settings → Email.
    fn rules_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.push(
            div()
                .px(px(20.))
                .pt(px(14.))
                .pb(px(10.))
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Rules")
                .into_any_element(),
        );
        rows.push(
            div()
                .px(px(20.))
                .pb(px(10.))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.5))
                .child("Rules run on incoming mail during a sync. Create, edit and delete them in Settings → Email.")
                .into_any_element(),
        );
        if self.rules.is_empty() {
            rows.push(
                div()
                    .debug_selector(|| "email-empty-rules".into())
                    .p(px(16.))
                    .child(
                        crate::primitives::EmptyState::new(
                            "filter",
                            "No rules yet",
                            "Create rules in Settings → Email to filter incoming mail.",
                        )
                        .compact()
                        .action(
                            crate::primitives::action_button(
                                "email-rules-settings",
                                "Open Email settings",
                                true,
                                cx.listener(|_, _, _, cx| cx.emit(Event::OpenSettings)),
                            )
                            .debug_selector(|| "email-rules-settings".into()),
                        )
                        .build(),
                    )
                    .into_any_element(),
            );
        } else {
            for rule in &self.rules {
                let mut actions: Vec<String> = Vec::new();
                if rule.actions.mark_read {
                    actions.push("mark read".into());
                }
                if rule.actions.star {
                    actions.push("star".into());
                }
                if rule.actions.archive {
                    actions.push("archive".into());
                }
                if rule.actions.trash {
                    actions.push("trash".into());
                }
                if let Some(folder) = &rule.actions.move_to {
                    actions.push(format!("move to {folder}"));
                }
                if let Some(label) = &rule.actions.add_label {
                    actions.push(format!("label {label}"));
                }
                let mut matches = Vec::new();
                if !rule.match_from.is_empty() {
                    matches.push(format!("from: {}", rule.match_from));
                }
                if !rule.match_subject.is_empty() {
                    matches.push(format!("subject: {}", rule.match_subject));
                }
                if !rule.match_folder.is_empty() {
                    matches.push(format!("folder: {}", rule.match_folder));
                }
                rows.push(
                    div()
                        .mx(px(20.))
                        .my(px(4.))
                        .p(px(12.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(content(0.08))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(rule.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(if rule.enabled {
                                            status_ok()
                                        } else {
                                            content(0.4)
                                        })
                                        .child(if rule.enabled { "Enabled" } else { "Disabled" }),
                                ),
                        )
                        .child(div().text_size(px(12.)).text_color(content(0.55)).child(
                            if matches.is_empty() {
                                "Matches every message".to_owned()
                            } else {
                                matches.join(" · ")
                            },
                        ))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(content(0.45))
                                .child(format!("Then: {}", actions.join(", "))),
                        )
                        .into_any_element(),
                );
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("email-rules-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .into_any_element()
    }
}

/// The inline style a run of text carries.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    code: bool,
}

/// One piece of a block: styled text, an image, or a line break.
enum Segment {
    Text {
        text: String,
        styles: Vec<(Range<usize>, InlineStyle)>,
        links: Vec<(Range<usize>, String)>,
    },
    Image {
        alt: String,
        local_path: Option<String>,
    },
    Break,
}

/// Flattens the render model's inlines into draw-ready segments, keeping
/// the style each byte range carries and the href of each link.
fn flatten(inlines: &[RenderInline], segments: &mut Vec<Segment>) {
    fn walk(
        inlines: &[RenderInline],
        style: InlineStyle,
        link: Option<&str>,
        text: &mut String,
        styles: &mut Vec<(Range<usize>, InlineStyle)>,
        links: &mut Vec<(Range<usize>, String)>,
        segments: &mut Vec<Segment>,
    ) {
        for inline in inlines {
            match inline {
                RenderInline::Text { text: value } => {
                    let start = text.len();
                    text.push_str(value);
                    styles.push((start..text.len(), style));
                    if let Some(href) = link {
                        links.push((start..text.len(), href.to_owned()));
                    }
                }
                RenderInline::Code { text: value } => {
                    let start = text.len();
                    text.push_str(value);
                    styles.push((
                        start..text.len(),
                        InlineStyle {
                            code: true,
                            ..style
                        },
                    ));
                    if let Some(href) = link {
                        links.push((start..text.len(), href.to_owned()));
                    }
                }
                RenderInline::Bold { inlines } => walk(
                    inlines,
                    InlineStyle {
                        bold: true,
                        ..style
                    },
                    link,
                    text,
                    styles,
                    links,
                    segments,
                ),
                RenderInline::Italic { inlines } => walk(
                    inlines,
                    InlineStyle {
                        italic: true,
                        ..style
                    },
                    link,
                    text,
                    styles,
                    links,
                    segments,
                ),
                RenderInline::Underline { inlines } => walk(
                    inlines,
                    InlineStyle {
                        underline: true,
                        ..style
                    },
                    link,
                    text,
                    styles,
                    links,
                    segments,
                ),
                RenderInline::Strike { inlines } => walk(
                    inlines,
                    InlineStyle {
                        strike: true,
                        ..style
                    },
                    link,
                    text,
                    styles,
                    links,
                    segments,
                ),
                RenderInline::Link { href, inlines } => {
                    walk(inlines, style, Some(href), text, styles, links, segments)
                }
                RenderInline::Image {
                    alt, local_path, ..
                } => {
                    flush(text, styles, links, segments);
                    segments.push(Segment::Image {
                        alt: alt.clone(),
                        local_path: local_path.clone(),
                    });
                }
                RenderInline::Break => {
                    flush(text, styles, links, segments);
                    segments.push(Segment::Break);
                }
            }
        }
    }
    fn flush(
        text: &mut String,
        styles: &mut Vec<(Range<usize>, InlineStyle)>,
        links: &mut Vec<(Range<usize>, String)>,
        segments: &mut Vec<Segment>,
    ) {
        if text.is_empty() {
            return;
        }
        segments.push(Segment::Text {
            text: std::mem::take(text),
            styles: std::mem::take(styles),
            links: std::mem::take(links),
        });
    }
    let mut text = String::new();
    let mut styles = Vec::new();
    let mut links = Vec::new();
    walk(
        inlines,
        InlineStyle::default(),
        None,
        &mut text,
        &mut styles,
        &mut links,
        segments,
    );
    flush(&mut text, &mut styles, &mut links, segments);
}

/// Draws one text segment with its highlights; links open in the browser.
fn text_segment(
    id: String,
    text: String,
    styles: Vec<(Range<usize>, InlineStyle)>,
    links: Vec<(Range<usize>, String)>,
    size: f32,
    strong: bool,
) -> AnyElement {
    let mut highlights = Vec::new();
    let mut fonts = Vec::new();
    for (range, style) in &styles {
        let mut highlight = HighlightStyle {
            color: Some(content(if strong { 1. } else { 0.85 })),
            font_weight: style.bold.then_some(FontWeight::SEMIBOLD),
            font_style: style.italic.then_some(FontStyle::Italic),
            ..Default::default()
        };
        if style.underline {
            highlight.underline = Some(UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            });
        }
        if style.strike {
            highlight.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            });
        }
        if style.code {
            highlight.background_color = Some(content(0.08));
            fonts.push((range.clone(), SharedString::from(crate::fonts::mono())));
        }
        highlights.push((range.clone(), highlight));
    }
    let mut link_ranges = Vec::new();
    let mut urls = Vec::new();
    for (range, href) in &links {
        link_ranges.push(range.clone());
        urls.push(href.clone());
        highlights.push((
            range.clone(),
            HighlightStyle {
                color: Some(accent_color()),
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: None,
                    wavy: false,
                }),
                ..Default::default()
            },
        ));
    }
    let styled = StyledText::new(text)
        .with_highlights(highlights)
        .with_font_family_overrides(fonts);
    let mut element = InteractiveText::new(SharedString::from(id), styled);
    if !link_ranges.is_empty() {
        element = element.on_click(link_ranges, move |ix, _, cx: &mut App| {
            if let Some(url) = urls.get(ix) {
                cx.open_url(url);
            }
        });
    }
    div()
        .text_size(px(size))
        .line_height(px(size + 7.))
        .text_color(content(0.85))
        .child(element)
        .into_any_element()
}

/// Draws one block's inlines as a column of segments.
fn inline_block(
    inlines: &[RenderInline],
    id: String,
    show_images: bool,
    size: f32,
    strong: bool,
) -> Vec<AnyElement> {
    let mut segments = Vec::new();
    flatten(inlines, &mut segments);
    let mut out = Vec::new();
    for (ix, segment) in segments.into_iter().enumerate() {
        let segment_id = format!("{id}-{ix}");
        match segment {
            Segment::Text {
                text,
                styles,
                links,
            } => out.push(text_segment(segment_id, text, styles, links, size, strong)),
            Segment::Image { alt, local_path } => {
                if show_images && let Some(path) = local_path {
                    out.push(
                        img(ImageSource::Resource(Resource::Path(
                            std::path::PathBuf::from(path).into(),
                        )))
                        .max_w(px(520.))
                        .rounded(px(6.))
                        .into_any_element(),
                    );
                } else {
                    out.push(
                        div()
                            .self_start()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(content(0.1))
                            .px(px(10.))
                            .py(px(6.))
                            .text_size(px(12.))
                            .text_color(content(0.45))
                            .child(if alt.is_empty() {
                                "Image blocked".to_owned()
                            } else {
                                format!("Image blocked: {alt}")
                            })
                            .into_any_element(),
                    );
                }
            }
            Segment::Break => out.push(div().h(px(8.)).into_any_element()),
        }
    }
    out
}

/// Renders the core's render model with mail typography.
fn render_doc(doc: &RenderDoc, show_images: bool, message_id: i64) -> Vec<AnyElement> {
    let mut out = Vec::new();
    for (ix, block) in doc.blocks.iter().enumerate() {
        let id = format!("email-body-{message_id}-{ix}");
        match block {
            RenderBlock::Paragraph { inlines } => {
                out.extend(inline_block(inlines, id, show_images, 13., false));
            }
            RenderBlock::Heading { level, inlines } => {
                let size = match level {
                    1 => 20.,
                    2 => 17.,
                    _ => 15.,
                };
                out.extend(inline_block(inlines, id, show_images, size, true));
            }
            RenderBlock::List { ordered, items } => {
                for (item_ix, item) in items.iter().enumerate() {
                    let marker = if *ordered {
                        format!("{}.", item_ix + 1)
                    } else {
                        "•".to_owned()
                    };
                    let mut row = vec![
                        div()
                            .w(px(20.))
                            .flex_shrink_0()
                            .text_size(px(13.))
                            .text_color(content(0.5))
                            .child(marker)
                            .into_any_element(),
                    ];
                    row.extend(inline_block(
                        item,
                        format!("{id}-{item_ix}"),
                        show_images,
                        13.,
                        false,
                    ));
                    out.push(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(6.))
                            .children(row)
                            .into_any_element(),
                    );
                }
            }
            RenderBlock::Quote { inlines } => {
                let rows = inline_block(inlines, id, show_images, 13., false);
                out.push(
                    div()
                        .border_l_2()
                        .border_color(content(0.15))
                        .pl(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .children(rows)
                        .into_any_element(),
                );
            }
            RenderBlock::Code { text } => {
                out.push(
                    div()
                        .w_full()
                        .rounded(px(6.))
                        .bg(content(0.05))
                        .p(px(10.))
                        .font_family(crate::fonts::mono())
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(content(0.85))
                        .child(text.clone())
                        .into_any_element(),
                );
            }
            RenderBlock::Hr => {
                out.push(
                    div()
                        .w_full()
                        .h(px(1.))
                        .my(px(6.))
                        .bg(content(0.1))
                        .into_any_element(),
                );
            }
        }
    }
    out
}
