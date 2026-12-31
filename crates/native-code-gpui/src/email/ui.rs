//! The Email view's render: three panes (accounts/folders, message list,
//! reading pane) that flex with the window, the rules panel, the compose
//! surface and the renderer that draws the core's `RenderDoc` with real
//! typography. Links open in the system browser; remote images stay blocked
//! until the user asks for them.
use super::*;
use gpui::{
    AnyElement, Div, FontStyle, FontWeight, HighlightStyle, Hsla, ImageSource, InteractiveText,
    Resource, Role, SharedString, Stateful, StrikethroughStyle, StyledText, UnderlineStyle, div,
    img, list, prelude::*, px,
};
use native_code_core::email::{
    AvatarKind, LiveMode, RenderBlock, RenderDoc, RenderInline, generated_style, initials,
};
use std::ops::Range;

/// A small floating tooltip matching the Settings menu tooltips.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(7.))
            .rounded_lg()
            .bg(floating_fill())
            .border_1()
            .border_color(content(0.12))
            .max_w(px(280.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(content(0.85))
            .child(self.0.clone())
    }
}

pub(super) fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// The generated monochrome circle used when no photo exists.
fn monogram_fill(name: &str, address: &str, size: f32) -> AnyElement {
    let (lightness, hue) = generated_style(address);
    let fill = gpui::hsla(hue / 360.0, 0.05, lightness, 1.0);
    let text_color = if lightness > 0.22 {
        content(0.92)
    } else {
        content(0.8)
    };
    div()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .bg(fill)
        .border_1()
        .border_color(content(0.12))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size * 0.38))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text_color)
        .child(initials(name, address))
        .into_any_element()
}

/// Draws a sender avatar: the cached photo when one exists, otherwise the
/// generated initials over a deterministic monochrome fill.
fn avatar_element(avatar: Option<&Avatar>, name: &str, address: &str, size: f32) -> AnyElement {
    let diameter = px(size);
    match avatar.map(|a| &a.kind) {
        Some(AvatarKind::Photo(path)) => img(ImageSource::Resource(Resource::Path(
            std::path::PathBuf::from(path).into(),
        )))
        .size(diameter)
        .flex_shrink_0()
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
            let fill = gpui::hsla(hue / 360.0, 0.05, *lightness, 1.0);
            let text_color = if *lightness > 0.22 {
                content(0.92)
            } else {
                content(0.8)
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
                .text_size(px(size * 0.38))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(text_color)
                .child(initials.clone())
                .into_any_element()
        }
        None => monogram_fill(name, address, size),
    }
}

/// The shape shared by the pill buttons; each caller sets its own colors and
/// hover once, since GPUI accepts a single hover style per element.
fn pill_shell(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    glyph: Option<&'static str>,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .focus_visible(crate::primitives::focus_ring)
        .h(px(30.))
        .px(px(11.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .when_some(glyph, |d, glyph| d.child(icon(glyph, 13.)))
        .child(label)
}

/// A small secondary/primary pill button used in toolbars and banners.
pub(super) fn small_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    glyph: Option<&'static str>,
    primary: bool,
) -> Stateful<Div> {
    let (bg, ink) = primary_action(true);
    pill_shell(id, label, glyph)
        .when(primary, |d| {
            d.bg(bg)
                .text_color(ink)
                .hover(move |s| s.bg(bg.opacity(0.88)))
        })
        .when(!primary, |d| {
            d.border_color(content(0.09))
                .bg(content(0.05))
                .text_color(content(0.78))
                .hover(|s| s.bg(content(0.09)).text_color(content(1.)))
        })
}

/// A borderless pill for the secondary choices beside a banner's main action.
fn quiet_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    glyph: &'static str,
) -> Stateful<Div> {
    pill_shell(id, label, Some(glyph))
        .h(px(28.))
        .text_color(content(0.48))
        .hover(|s| s.bg(content(0.06)).text_color(content(0.85)))
}

/// A small toolbar button with an icon and a label.
fn tool_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    glyph: &'static str,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .tab_index(0)
        .focus_visible(crate::primitives::focus_ring)
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded(px(8.))
        .border_1()
        .border_color(gpui::transparent_black())
        .text_size(px(12.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.72))
        .cursor_pointer()
        .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
        .child(icon(glyph, 13.))
        .child(label)
}

/// A square icon-only button with a tooltip.
pub(super) fn icon_action(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    glyph: &'static str,
    disabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex_shrink_0()
        .size(px(34.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(9.))
        .border_1()
        .border_color(content(0.08))
        .bg(content(0.04))
        .text_color(content(0.7))
        .when(disabled, |d| d.opacity(0.45))
        .when(!disabled, |d| {
            d.tab_index(0)
                .focus_visible(crate::primitives::focus_ring)
                .cursor_pointer()
                .hover(|s| s.bg(content(0.09)).text_color(content(1.)))
        })
        .child(icon(glyph, 15.))
}

/// A sidebar row: icon, label and an optional trailing badge. Height is
/// fixed so badges appearing or changing never shift the list.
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
        .aria_label(match &badge {
            Some(count) => format!("{label}, {count} unread"),
            None => label.clone(),
        })
        .aria_selected(selected)
        .tab_index(0)
        .focus_visible(crate::primitives::focus_ring)
        .w_full()
        .h(px(32.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(9.))
        .rounded(px(9.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(if selected { 1. } else { 0.68 }))
        .when(selected, |d| d.bg(content(0.09)))
        .cursor_pointer()
        .hover(|s| s.bg(content(0.06)).text_color(content(1.)))
        .child(icon(glyph, 15.).text_color(content(if selected { 0.9 } else { 0.42 })))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when_some(badge, |d, badge| {
            d.child(
                div()
                    .flex_shrink_0()
                    .min_w(px(20.))
                    .h(px(18.))
                    .px(px(5.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(content(if selected { 0.12 } else { 0.06 }))
                    .text_size(px(10.5))
                    .line_height(px(18.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(if selected { 0.85 } else { 0.55 }))
                    .child(badge),
            )
        })
}

fn caption(text: &'static str) -> Div {
    div()
        .px(px(12.))
        .pt(px(14.))
        .pb(px(5.))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(content(0.38))
        .child(text)
}

/// The calm status line of the background worker, always derived from the
/// service's real `LiveStatus` (never a decorative claim).
fn live_status_view(status: Option<&LiveStatus>) -> (&'static str, Hsla, Option<String>) {
    match status.map(|status| status.mode) {
        Some(LiveMode::Idle) => (
            "Live",
            status_ok(),
            Some("New mail arrives automatically.".to_owned()),
        ),
        Some(LiveMode::Polling) => (
            "Polling",
            content(0.6),
            Some("Checking for new mail automatically.".to_owned()),
        ),
        Some(LiveMode::Syncing) => ("Syncing…", accent_color(), None),
        Some(LiveMode::Connecting) => ("Connecting…", content(0.6), None),
        Some(LiveMode::Backoff) => (
            "Reconnecting…",
            status_warn(),
            status.and_then(|status| status.error.clone()),
        ),
        Some(LiveMode::VaultLocked) => (
            "Vault locked",
            status_warn(),
            Some("Unlock the vault to check mail.".to_owned()),
        ),
        Some(LiveMode::Off) | None => (
            "Manual refresh",
            content(0.45),
            Some("Automatic sync is off.".to_owned()),
        ),
    }
}

/// A skeleton row that breathes with the shared clock while the list loads.
fn skeleton_row(index: usize) -> AnyElement {
    let block = |slot: &str, width: f32, height: f32| {
        crate::primitives::skeleton(
            SharedString::from(format!("email-skeleton-{slot}-{index}")),
            width,
            height,
        )
        .into_any_element()
    };
    div()
        .w_full()
        .px(px(16.))
        .py(px(14.))
        .flex()
        .items_start()
        .gap(px(12.))
        .border_b_1()
        .border_color(content(0.04))
        .child(
            div()
                .size(px(36.))
                .flex_shrink_0()
                .rounded_full()
                .overflow_hidden()
                .child(block("avatar", 36., 36.)),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(7.))
                .pt(px(3.))
                .child(block("sender", 150., 12.))
                .child(block("subject", 240., 11.))
                .child(block("preview", 300., 10.)),
        )
        .into_any_element()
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
            .bg(pane_fill())
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.on_key(event, window, cx)
            }))
            .child(body)
            .when_some(compose, |d, compose| d.child(compose))
    }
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
        let banners: Vec<AnyElement> = self
            .error
            .clone()
            .map(|error| (error, status_fail(), "alert-circle", "email-error"))
            .into_iter()
            .chain(
                self.notice
                    .clone()
                    .map(|notice| (notice, status_ok(), "check-circle-2", "email-notice")),
            )
            .map(|(message, tone, glyph, selector)| {
                let debug = selector.to_owned();
                div()
                    .debug_selector(move || debug.clone())
                    .max_w(px(520.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(content(0.1))
                    .bg(floating_fill())
                    .px(px(14.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(tone)
                    .shadow(vec![
                        gpui::BoxShadow::new(px(0.), px(8.), black(0.28)).blur_radius(px(24.)),
                    ])
                    .child(icon(glyph, 14.).text_color(tone))
                    .child(div().min_w_0().child(message))
                    .child(
                        div()
                            .id(SharedString::from(format!("{selector}-dismiss")))
                            .role(Role::Button)
                            .aria_label("Dismiss")
                            .tab_index(0)
                            .focus_visible(crate::primitives::focus_ring)
                            .size(px(22.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .text_color(content(0.5))
                            .cursor_pointer()
                            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                            .child(icon("close", 12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                this.notice = None;
                                cx.notify();
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .child(sidebar)
            .child(rest)
            .when(!banners.is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(16.))
                        .flex()
                        .justify_center()
                        .px(px(16.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap(px(6.))
                                .children(banners),
                        ),
                )
            })
            .into_any_element()
    }

    fn account_row(&self, status: &AccountStatus, cx: &mut Context<Self>) -> AnyElement {
        let id = status.account.id.clone();
        let selected = self.account_id.as_deref() == Some(id.as_str());
        let label = if status.account.name.is_empty() {
            status.account.address.clone()
        } else {
            status.account.name.clone()
        };
        let secondary = if status.account.name.is_empty() {
            String::new()
        } else {
            status.account.address.clone()
        };
        let aria = if status.unread_total > 0 {
            format!("{label}, {} unread", status.unread_total)
        } else {
            label.clone()
        };
        div()
            .id(SharedString::from(format!("email-account-{id}")))
            .role(Role::Button)
            .aria_label(aria)
            .aria_selected(selected)
            .tab_index(0)
            .focus_visible(crate::primitives::focus_ring)
            .w_full()
            .h(px(46.))
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(9.))
            .rounded(px(10.))
            .when(selected, |d| d.bg(content(0.08)))
            .cursor_pointer()
            .hover(|s| s.bg(content(0.055)))
            .child(monogram_fill(
                &status.account.name,
                &status.account.address,
                28.,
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
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(if selected { 1. } else { 0.8 }))
                            .child(label),
                    )
                    .when(!secondary.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(10.5))
                                .line_height(px(14.))
                                .text_color(content(0.4))
                                .child(secondary),
                        )
                    }),
            )
            .when(status.unread_total > 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .min_w(px(20.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(content(0.92))
                        .text_color(shell_fill())
                        .text_size(px(10.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(model::unread_badge_label(status.unread_total)),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select_account(id.clone(), cx)))
            .into_any_element()
    }

    fn live_footer(&self) -> AnyElement {
        let (label, tone, detail) = if self.accounts.is_empty() {
            (
                "Not connected",
                content(0.4),
                Some("Add an account in Settings → Email.".to_owned()),
            )
        } else {
            let status = self
                .account_id
                .as_deref()
                .and_then(|id| self.live_statuses.get(id));
            live_status_view(status)
        };
        div()
            .debug_selector(|| "email-live-status".into())
            .flex_shrink_0()
            .px(px(14.))
            .py(px(11.))
            .border_t_1()
            .border_color(content(0.06))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(div().size(px(6.)).rounded_full().bg(tone))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.78))
                            .child(label),
                    ),
            )
            .when_some(detail, |d, detail| {
                d.child(
                    div()
                        .pl(px(13.))
                        .truncate()
                        .text_size(px(10.5))
                        .line_height(px(15.))
                        .text_color(content(0.4))
                        .child(detail),
                )
            })
            .into_any_element()
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        if !self.accounts.is_empty() {
            rows.push(caption("Accounts").into_any_element());
            for status in &self.accounts {
                rows.push(self.account_row(status, cx));
            }
        }
        let refresh_label = if self.syncing {
            "Syncing mail…"
        } else {
            "Check for new mail"
        };
        rows.push(
            div()
                .px(px(12.))
                .pt(px(8.))
                .pb(px(4.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    small_button("email-new-message", "Compose", Some("pencil-edit"), true)
                        .debug_selector(|| "email-new-message".into())
                        .flex_1()
                        .h(px(34.))
                        .on_click(cx.listener(|this, _, _, cx| this.new_message(cx))),
                )
                .child(
                    icon_action("email-refresh", refresh_label, "refresh-cw", self.syncing)
                        .debug_selector(|| "email-refresh".into())
                        .tooltip(tooltip(refresh_label))
                        .on_click(cx.listener(|this, _, _, cx| this.sync(cx))),
                )
                .into_any_element(),
        );
        if self.accounts.is_empty() && self.loaded {
            rows.push(
                div()
                    .debug_selector(|| "email-empty-accounts".into())
                    .px(px(12.))
                    .pb(px(4.))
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
        if !self.accounts.is_empty() {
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
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.select_folder(selection, cx)),
                        )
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
        }

        let unread_total: i64 = self.accounts.iter().map(|status| status.unread_total).sum();
        div()
            .debug_selector(|| "email-sidebar".into())
            .w(px(model::SIDEBAR_WIDTH))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(sidebar_surface())
            .border_r_1()
            .border_color(content(0.06))
            .child(
                div()
                    .h(px(model::PANE_HEADER))
                    .flex_shrink_0()
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child("Email"),
                    )
                    .when(unread_total > 0, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.45))
                                .child(format!(
                                    "{} unread",
                                    model::unread_badge_label(unread_total)
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .id("email-sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb(px(10.))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .child(self.live_footer())
            .into_any_element()
    }

    fn message_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let title = self.selection.label(&self.folders);
        let search = self.search.clone();
        let empty_body = if self.loading && self.messages.is_empty() {
            Some(
                div()
                    .id("email-message-list")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .children((0..7).map(skeleton_row))
                    .into_any_element(),
            )
        } else if self.messages.is_empty() {
            let has_query = !self.search.read(cx).content.trim().is_empty();
            let empty = if self.accounts.is_empty() {
                crate::primitives::EmptyState::new(
                    "mail",
                    "No email accounts yet",
                    "Connect an IMAP or SMTP account to read and send mail from Native Code.",
                )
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
                    "New mail arrives and appears automatically. You can still check now.",
                )
                .compact()
                .action(
                    crate::primitives::action_button(
                        "email-empty-refresh",
                        "Check now",
                        false,
                        cx.listener(|this, _, _, cx| this.sync(cx)),
                    )
                    .debug_selector(|| "email-empty-action".into()),
                )
            };
            Some(
                div()
                    .debug_selector(|| "email-empty-list".into())
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(12.))
                    .child(empty.build())
                    .into_any_element(),
            )
        } else {
            None
        };
        let list_body = empty_body.unwrap_or_else(|| {
            list(
                self.list.clone(),
                cx.processor(|this, ix: usize, _, cx| {
                    let message = this.messages.get(ix);
                    match message {
                        Some(message) => this.message_row(message, cx),
                        None => div().into_any_element(),
                    }
                }),
            )
            .flex_1()
            .min_h_0()
            .into_any_element()
        });
        div()
            .debug_selector(|| "email-list-pane".into())
            .w(px(model::LIST_WIDTH))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(content(0.06))
            .child(
                div()
                    .h(px(model::PANE_HEADER))
                    .px(px(16.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(content(0.06))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child(title),
                    )
                    .when(!self.messages.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .h(px(20.))
                                .px(px(7.))
                                .rounded_full()
                                .bg(content(0.05))
                                .flex()
                                .items_center()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.45))
                                .child(
                                    self.total_messages
                                        .max(self.messages.len() as i64)
                                        .to_string(),
                                ),
                        )
                    }),
            )
            .child(
                div().px(px(12.)).py(px(10.)).flex_shrink_0().child(
                    div()
                        .h(px(34.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(content(0.07))
                        .bg(content(0.03))
                        .child(icon("search", 14.).text_color(content(0.35)))
                        .child(div().flex_1().min_w_0().child(search)),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(list_body)
                    .when(
                        (self.messages.len() as i64) < self.total_messages && self.page_limit < 500,
                        |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(12.))
                                    .py(px(10.))
                                    .flex()
                                    .justify_center()
                                    .border_t_1()
                                    .border_color(content(0.04))
                                    .child(
                                        small_button(
                                            "email-load-more",
                                            "Load more",
                                            Some("chevron-down"),
                                            false,
                                        )
                                        .debug_selector(|| "email-load-more".into())
                                        .h(px(30.))
                                        .on_click(cx.listener(|this, _, _, cx| this.load_more(cx))),
                                    ),
                            )
                        },
                    ),
            )
            .into_any_element()
    }

    fn message_row(&self, message: &MessageSummary, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(test)]
        self.rows_built.set(self.rows_built.get().saturating_add(1));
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
            .tab_index(0)
            .focus_visible(crate::primitives::focus_ring)
            .relative()
            .w_full()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .items_start()
            .gap(px(12.))
            .border_b_1()
            .border_color(content(0.04))
            .when(selected, |d| d.bg(content(0.075)))
            .cursor_pointer()
            .hover(|s| s.bg(content(0.045)))
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(10.))
                        .bottom(px(10.))
                        .w(px(2.))
                        .rounded_full()
                        .bg(accent_color()),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| this.select(id, cx)))
            .child(avatar_element(
                avatar.as_ref(),
                &message.from_name,
                &message.from_addr,
                36.,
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
                                    .line_height(px(17.))
                                    .font_weight(if unread {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(content(if unread { 1. } else { 0.72 }))
                                    .child(sender),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(10.5))
                                    .text_color(content(0.4))
                                    .child(model::list_date(message.date_ms)),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .line_height(px(17.))
                            .font_weight(if unread {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(content(if unread { 0.92 } else { 0.55 }))
                            .child(subject),
                    )
                    .when(!message.preview.is_empty(), |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .text_color(content(0.38))
                                .child(message.preview.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(16.))
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(7.))
                    .pt(px(2.))
                    .when(message.is_flagged(), |d| {
                        d.child(icon("star-filled", 12.).text_color(accent_color()))
                    })
                    .when(message.has_attachments, |d| {
                        d.child(icon("bot-attach", 12.).text_color(content(0.38)))
                    })
                    .when(unread, |d| {
                        d.child(div().size(px(7.)).rounded_full().bg(accent_color()))
                    }),
            )
            .into_any_element()
    }

    fn reading_empty_state() -> AnyElement {
        let key_hint = |label: &'static str, key: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(crate::primitives::keycap(key, false))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(content(0.42))
                        .child(label),
                )
        };
        div()
            .debug_selector(|| "email-empty-reading".into())
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .p(px(24.))
            .child(
                div()
                    .size(px(52.))
                    .rounded(px(16.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.04))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("mail", 22.).text_color(content(0.45))),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(19.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.82))
                    .child("Select a message to read"),
            )
            .child(
                div()
                    .max_w(px(300.))
                    .text_center()
                    .text_size(px(11.5))
                    .line_height(px(17.))
                    .text_color(content(0.42))
                    .child("Pick a message from the list, or move through your inbox with the keyboard."),
            )
            .child(
                div()
                    .mt(px(4.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(key_hint("Navigate", "j / k"))
                    .child(key_hint("Open", "Enter"))
                    .child(key_hint("Reply", "r")),
            )
            .into_any_element()
    }

    fn reading_pane(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.selection == Selection::Rules {
            return self.rules_panel(cx);
        }
        if self.detail_loading && self.detail.is_none() {
            return div()
                .debug_selector(|| "email-reading-pane".into())
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    crate::primitives::EmptyState::new(
                        "mail",
                        "Loading message…",
                        "Fetching the selected message from your mailbox.",
                    )
                    .compact()
                    .build(),
                )
                .into_any_element();
        }
        let Some(detail) = self.detail.clone() else {
            return div()
                .debug_selector(|| "email-reading-pane".into())
                .size_full()
                .child(Self::reading_empty_state())
                .into_any_element();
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
        let flag_label = if summary.is_flagged() {
            "Unstar"
        } else {
            "Star"
        };
        let flag_glyph = if summary.is_flagged() {
            "star-filled"
        } else {
            "star"
        };
        let unread_label = if summary.is_unread() {
            "Mark read"
        } else {
            "Mark unread"
        };
        let mut body_rows: Vec<AnyElement> = Vec::new();
        if self.body_loading {
            body_rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        crate::primitives::skeleton(
                            SharedString::from("email-body-loading-a"),
                            520.,
                            13.,
                        )
                        .into_any_element(),
                    )
                    .child(
                        crate::primitives::skeleton(
                            SharedString::from("email-body-loading-b"),
                            440.,
                            13.,
                        )
                        .into_any_element(),
                    )
                    .child(
                        crate::primitives::skeleton(
                            SharedString::from("email-body-loading-c"),
                            360.,
                            13.,
                        )
                        .into_any_element(),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(11.5))
                            .text_color(content(0.42))
                            .child(icon("refresh-cw", 13.))
                            .child("Downloading the message…"),
                    )
                    .into_any_element(),
            );
        } else if let Some(doc) = &detail.body_doc {
            body_rows.extend(render_doc(doc, show_images, id));
        } else if let Some(text) = &detail.body_text {
            body_rows.push(
                div()
                    .text_size(px(13.5))
                    .line_height(px(21.))
                    .text_color(content(0.85))
                    .whitespace_normal()
                    .child(text.clone())
                    .into_any_element(),
            );
        } else if self.detail_error.is_none() {
            body_rows.push(
                div()
                    .text_size(px(12.5))
                    .text_color(content(0.45))
                    .child("This message has no body.")
                    .into_any_element(),
            );
        }
        let header_avatar = self.avatar_cached(&summary.from_addr);
        let toolbar = div()
            .relative()
            .flex()
            .items_center()
            .flex_wrap()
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
            .child(div().w(px(1.)).h(px(16.)).mx(px(4.)).bg(content(0.08)))
            .child(
                tool_button("email-star", flag_label, flag_glyph)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_flagged(cx))),
            )
            .child(
                tool_button("email-archive", "Archive", "archive")
                    .on_click(cx.listener(|this, _, _, cx| this.archive(cx))),
            )
            .when(!self.in_trash(), |d| {
                d.child(
                    tool_button("email-trash", "Trash", "trash")
                        .debug_selector(|| "email-trash".into())
                        .on_click(cx.listener(|this, _, _, cx| this.trash(cx))),
                )
            })
            .when(self.in_trash(), |d| {
                d.child(
                    tool_button("email-restore", "Restore", "inbox")
                        .debug_selector(|| "email-restore".into())
                        .on_click(cx.listener(|this, _, _, cx| this.restore(cx))),
                )
                .child(
                    tool_button("email-delete", "Delete", "trash")
                        .debug_selector(|| "email-delete".into())
                        .text_color(status_fail())
                        .on_click(cx.listener(|this, _, _, cx| this.request_delete(cx))),
                )
            })
            .child(
                tool_button("email-unread", unread_label, "circle-dot")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_unread(cx))),
            )
            .child(
                tool_button("email-move", "Move", "folder").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.move_menu_open = !this.move_menu_open;
                        cx.notify();
                    },
                )),
            )
            .when(self.move_menu_open, |d| d.child(self.move_menu(cx)));

        let attachments = (!detail.attachments.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children(detail.attachments.iter().map(|attachment| {
                    let attachment_id = attachment.id;
                    let download_label = if attachment.downloaded {
                        "Downloaded"
                    } else {
                        "Download attachment"
                    };
                    div()
                        .id(SharedString::from(format!(
                            "email-attachment-{attachment_id}"
                        )))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(44.))
                        .pl(px(8.))
                        .pr(px(6.))
                        .rounded(px(10.))
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.03))
                        .child(
                            div()
                                .size(px(28.))
                                .flex_shrink_0()
                                .rounded(px(7.))
                                .bg(content(0.06))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon("file", 14.).text_color(content(0.6))),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .max_w(px(230.))
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(0.82))
                                        .child(attachment.filename.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(content(0.4))
                                        .child(model::size_label(attachment.size)),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!(
                                    "email-attachment-download-{attachment_id}"
                                )))
                                .role(Role::Button)
                                .aria_label(download_label)
                                .tab_index(0)
                                .focus_visible(crate::primitives::focus_ring)
                                .size(px(28.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.))
                                .text_color(if attachment.downloaded {
                                    status_ok()
                                } else {
                                    content(0.55)
                                })
                                .cursor_pointer()
                                .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                                .tooltip(tooltip(download_label))
                                .child(icon(
                                    if attachment.downloaded {
                                        "check"
                                    } else {
                                        "browser-download"
                                    },
                                    14.,
                                ))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.download_attachment(attachment_id, cx)
                                })),
                        )
                }))
        });

        let images_banner = if detail.has_remote_images && !show_images {
            Some(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.03))
                    .px(px(12.))
                    .py(px(9.))
                    .child(icon("shield", 14.).text_color(content(0.5)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(150.))
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.55))
                            .child("Remote images are blocked for your privacy."),
                    )
                    .child(
                        small_button(
                            "email-show-images",
                            if images_loading {
                                "Loading images…"
                            } else {
                                "Show images"
                            },
                            Some("eye"),
                            false,
                        )
                        .h(px(28.))
                        .on_click(cx.listener(|this, _, _, cx| this.show_remote_images(cx))),
                    )
                    .child(
                        quiet_button("email-trust-sender", "Always for this sender", "shield")
                            .debug_selector(|| "email-trust-sender".into())
                            .on_click(cx.listener(|this, _, _, cx| this.trust_sender_images(cx))),
                    )
                    .into_any_element(),
            )
        } else if detail.has_remote_images && show_images {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        quiet_button("email-hide-images", "Hide images", "bell-off")
                            .debug_selector(|| "email-hide-images".into())
                            .on_click(cx.listener(|this, _, _, cx| this.hide_remote_images(cx))),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

        div()
            .debug_selector(|| "email-reading-pane".into())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(
                // Header: subject, sender, date and the action toolbar.
                div()
                    .px(px(28.))
                    .pt(px(22.))
                    .pb(px(16.))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .border_b_1()
                    .border_color(content(0.06))
                    .child(
                        div()
                            .text_size(px(20.))
                            .line_height(px(27.))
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
                            .gap(px(12.))
                            .child(avatar_element(
                                header_avatar.as_ref(),
                                &summary.from_name,
                                &summary.from_addr,
                                40.,
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .line_height(px(17.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(content(0.92))
                                            .child(sender),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(11.))
                                            .line_height(px(15.))
                                            .text_color(content(0.42))
                                            .child(format!("To: {}", summary.to_addrs.join(", "))),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(content(0.42))
                                    .child(model::full_date(summary.date_ms)),
                            ),
                    )
                    .child(toolbar),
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
                            .px(px(28.))
                            .py(px(22.))
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .when_some(attachments, |d, attachments| d.child(attachments))
                            .when_some(images_banner, |d, banner| d.child(banner))
                            .when(self.confirm_delete && self.in_trash(), |d| {
                                d.child(
                                    div()
                                        .debug_selector(|| "email-delete-confirm".into())
                                        .flex()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(8.))
                                        .rounded(px(10.))
                                        .border_1()
                                        .border_color(content(0.14))
                                        .bg(content(0.03))
                                        .px(px(12.))
                                        .py(px(9.))
                                        .child(icon("alert-circle", 14.).text_color(status_fail()))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(180.))
                                                .text_size(px(12.))
                                                .line_height(px(17.))
                                                .text_color(content(0.75))
                                                .child("Delete this message permanently? This can't be undone."),
                                        )
                                        .child(
                                            quiet_button("email-delete-cancel", "Cancel", "undo")
                                                .debug_selector(|| "email-delete-cancel".into())
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cancel_delete(cx)
                                                })),
                                        )
                                        .child(
                                            small_button(
                                                "email-delete-confirm-button",
                                                "Delete permanently",
                                                Some("trash"),
                                                false,
                                            )
                                            .debug_selector(|| "email-delete-confirm-button".into())
                                            .text_color(status_fail())
                                            .on_click(cx.listener(|this, _, _, cx| this.delete(cx))),
                                        ),
                                )
                            })
                            .when_some(self.detail_error.clone(), |d, error| {
                                d.child(
                                    div()
                                        .debug_selector(|| "email-body-error".into())
                                        .flex()
                                        .items_center()
                                        .gap(px(7.))
                                        .rounded(px(9.))
                                        .border_1()
                                        .border_color(content(0.08))
                                        .bg(content(0.03))
                                        .px(px(11.))
                                        .py(px(8.))
                                        .text_size(px(12.))
                                        .text_color(status_fail())
                                        .child(icon("alert-circle", 14.))
                                        .child(div().flex_1().min_w_0().child(error))
                                        .child(
                                            small_button(
                                                "email-retry-body",
                                                "Retry",
                                                Some("refresh-cw"),
                                                false,
                                            )
                                            .debug_selector(|| "email-retry-body".into())
                                            .h(px(28.))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if let Some(id) = this.selected {
                                                    this.fetch_body(id, cx);
                                                }
                                            })),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .max_w(px(780.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(10.))
                                    .children(body_rows),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The folder picker for the open message, anchored under the toolbar.
    fn move_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.detail.as_ref().map(|detail| detail.summary.folder_id);
        div()
            .id("email-move-menu")
            .absolute()
            .top(px(36.))
            .left_0()
            .w(px(224.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .rounded(px(12.))
            .border_1()
            .border_color(content(0.12))
            .bg(floating_fill())
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(8.), black(0.3)).blur_radius(px(24.)),
            ])
            .p(px(4.))
            .flex()
            .flex_col()
            .children(self.folders.iter().map(|folder| {
                let id = folder.id;
                let disabled = Some(id) == current;
                div()
                    .id(SharedString::from(format!("email-move-{id}")))
                    .role(Role::Button)
                    .aria_label(folder.name.clone())
                    .when(!disabled, |d| {
                        d.tab_index(0).focus_visible(crate::primitives::focus_ring)
                    })
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .text_color(content(if disabled { 0.35 } else { 0.82 }))
                    .when(!disabled, |d| {
                        d.cursor_pointer().hover(|s| s.bg(content(0.08)))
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
        if self.rules.is_empty() {
            rows.push(
                div()
                    .debug_selector(|| "email-empty-rules".into())
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .child(
                        crate::primitives::EmptyState::new(
                            "filter",
                            "No rules yet",
                            "Rules run on incoming mail during a sync. Create one in Settings → Email.",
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
                        .p(px(14.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(content(0.07))
                        .bg(content(0.03))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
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
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(0.92))
                                        .child(rule.name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(5.))
                                        .text_size(px(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if rule.enabled {
                                            status_ok()
                                        } else {
                                            content(0.4)
                                        })
                                        .child(div().size(px(5.)).rounded_full().bg(
                                            if rule.enabled {
                                                status_ok()
                                            } else {
                                                content(0.35)
                                            },
                                        ))
                                        .child(if rule.enabled { "Enabled" } else { "Disabled" }),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.58))
                                .child(if matches.is_empty() {
                                    "Matches every message".to_owned()
                                } else {
                                    matches.join(" · ")
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.42))
                                .child(format!("Then: {}", actions.join(", "))),
                        )
                        .into_any_element(),
                );
            }
        }
        div()
            .debug_selector(|| "email-rules-pane".into())
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(model::PANE_HEADER))
                    .px(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(content(0.06))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child("Rules"),
                    ),
            )
            .child(
                div()
                    .px(px(20.))
                    .pt(px(16.))
                    .pb(px(10.))
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.5))
                    .child(
                        "Rules run on incoming mail during a sync. Create, edit and delete them in Settings → Email.",
                    ),
            )
            .child(if self.rules.is_empty() {
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .children(rows)
                    .into_any_element()
            } else {
                div()
                    .id("email-rules-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(20.))
                    .pb(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(rows)
                    .into_any_element()
            })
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
                        .max_w(px(560.))
                        .rounded(px(8.))
                        .into_any_element(),
                    );
                } else {
                    out.push(
                        div()
                            .self_start()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(content(0.1))
                            .bg(content(0.03))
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
                out.extend(inline_block(inlines, id, show_images, 13.5, false));
            }
            RenderBlock::Heading { level, inlines } => {
                let size = match level {
                    1 => 20.,
                    2 => 17.,
                    _ => 15.5,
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
                            .text_size(px(13.5))
                            .line_height(px(20.5))
                            .text_color(content(0.5))
                            .child(marker)
                            .into_any_element(),
                    ];
                    row.extend(inline_block(
                        item,
                        format!("{id}-{item_ix}"),
                        show_images,
                        13.5,
                        false,
                    ));
                    out.push(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(4.))
                            .children(row)
                            .into_any_element(),
                    );
                }
            }
            RenderBlock::Quote { inlines } => {
                let rows = inline_block(inlines, id, show_images, 13.5, false);
                out.push(
                    div()
                        .border_l_2()
                        .border_color(content(0.18))
                        .pl(px(14.))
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
                        .rounded(px(10.))
                        .border_1()
                        .border_color(content(0.06))
                        .bg(content(0.04))
                        .p(px(12.))
                        .font_family(crate::fonts::mono())
                        .text_size(px(12.5))
                        .line_height(px(19.))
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use native_code_core::email::{MessageDetail, MessageSummary};

    fn message_with_remote_images() -> MessageDetail {
        MessageDetail {
            summary: MessageSummary {
                id: 7,
                account_id: "account".into(),
                folder_id: 1,
                folder_name: "INBOX".into(),
                uid: 7,
                thread_id: "thread".into(),
                subject: "Newsletter".into(),
                from_name: "Sender".into(),
                from_addr: "sender@example.com".into(),
                to_addrs: vec!["me@example.com".into()],
                date_ms: 1_700_000_000_000,
                preview: "Hello".into(),
                flags: 0,
                has_attachments: false,
                size: 10,
                labels: Vec::new(),
            },
            cc_addrs: Vec::new(),
            message_id: "<7@example.com>".into(),
            in_reply_to: None,
            references: Vec::new(),
            body_text: Some("Hello".into()),
            body_html: None,
            body_doc: None,
            body_pending: false,
            has_remote_images: true,
            attachments: Vec::new(),
        }
    }

    #[gpui::test]
    fn email_list_virtualizes_two_hundred_messages(cx: &mut TestAppContext) {
        use gpui::{Bounds, WindowBounds, WindowOptions, point, size};
        let window = cx.update(|cx| {
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(0.), px(0.)),
                        size(px(1100.), px(700.)),
                    ))),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|cx| {
                        let mut view = Email::new(cx);
                        view.messages = (0..200)
                            .map(|ix| MessageSummary {
                                id: ix as i64 + 1,
                                account_id: "account".into(),
                                folder_id: 1,
                                folder_name: "INBOX".into(),
                                uid: ix as u32 + 1,
                                thread_id: format!("thread-{ix}"),
                                subject: format!("Subject {ix}"),
                                from_name: "Sender".into(),
                                from_addr: "sender@example.com".into(),
                                to_addrs: vec!["me@example.com".into()],
                                date_ms: 1_700_000_000_000 + ix as i64,
                                preview: "Hello".into(),
                                flags: 0,
                                has_attachments: false,
                                size: 10,
                                labels: Vec::new(),
                            })
                            .collect();
                        view.list.reset(200);
                        view
                    })
                },
            )
            .unwrap()
        });
        window.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.refresh().unwrap();
        cx.run_until_parked();
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        window
            .update(cx, |view: &mut Email, _, _| view.rows_built.set(0))
            .unwrap();
        let mut total = 0.0f64;
        let mut worst = 0.0f64;
        for _ in 0..5 {
            let frame = std::time::Instant::now();
            window.update(cx, |_, _, cx| cx.notify()).unwrap();
            visual.refresh().unwrap();
            cx.run_until_parked();
            let ms = frame.elapsed().as_secs_f64() * 1000.;
            total += ms;
            worst = worst.max(ms);
        }
        let built = window
            .update(cx, |view, _, _| view.rows_built.get())
            .unwrap();
        println!(
            "PROBE email::list(200 messages) refresh: worst {worst:.2} ms/frame, average {:.2} ms, rows built: {built}",
            total / 5.
        );
        assert!(built > 0, "visible rows render");
        assert!(built < 100, "only visible rows materialize, built {built}");
    }

    #[gpui::test]
    fn a_message_with_remote_images_draws_its_banner_blocked_and_shown(cx: &mut TestAppContext) {
        let (view, visual) = cx.add_window_view(|window, cx| {
            window.activate_a11y();
            Email::new(cx)
        });
        for shown in [false, true] {
            view.update(visual, |view, cx| {
                view.detail = Some(message_with_remote_images());
                if shown {
                    view.show_images.insert(7);
                }
                cx.notify();
            });
            visual.run_until_parked();
            visual.refresh().unwrap();
            assert_eq!(visual.debug_bounds("email-trust-sender").is_some(), !shown);
            assert_eq!(visual.debug_bounds("email-hide-images").is_some(), shown);
            let repeated = visual.update(|window, _| window.repeated_element_ids());
            assert!(repeated.is_empty(), "{repeated:?}");
        }
    }

    #[gpui::test]
    fn trash_actions_confirm_before_permanent_delete(cx: &mut TestAppContext) {
        let (view, visual) = cx.add_window_view(|_, cx| {
            let mut view = Email::new(cx);
            view.selection = Selection::Smart(SmartFolder::Trash);
            view.selected = Some(7);
            view.detail = Some(message_with_remote_images());
            view
        });
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("email-restore").is_some());
        assert!(visual.debug_bounds("email-delete").is_some());
        assert!(
            visual.debug_bounds("email-delete-confirm").is_none(),
            "permanent delete waits for explicit confirmation"
        );

        view.update(visual, |view, cx| view.request_delete(cx));
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("email-delete-confirm").is_some());
        assert!(visual.debug_bounds("email-delete-confirm-button").is_some());
        assert!(visual.debug_bounds("email-delete-cancel").is_some());

        view.update(visual, |view, cx| view.cancel_delete(cx));
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("email-delete-confirm").is_none());

        // Outside Trash the toolbar offers Trash, not Restore / Delete.
        view.update(visual, |view, cx| {
            view.selection = Selection::Smart(SmartFolder::Inbox);
            cx.notify();
        });
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("email-trash").is_some());
        assert!(visual.debug_bounds("email-restore").is_none());
        assert!(visual.debug_bounds("email-delete").is_none());
    }

    #[gpui::test]
    fn a_body_download_error_offers_a_retry(cx: &mut TestAppContext) {
        let (view, visual) = cx.add_window_view(|_, cx| Email::new(cx));
        view.update(visual, |view, cx| {
            let mut detail = message_with_remote_images();
            detail.body_text = None;
            detail.has_remote_images = false;
            view.detail = Some(detail);
            view.detail_error = Some("The network dropped.".into());
            cx.notify();
        });
        visual.run_until_parked();
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("email-body-error").is_some());
        let retry = visual
            .debug_bounds("email-retry-body")
            .expect("retry button");
        assert!(retry.size.width > px(0.));
    }
}
