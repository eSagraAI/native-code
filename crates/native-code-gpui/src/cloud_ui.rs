//! Shared Native Code account UI: the client abstraction, one observably
//! shared status entity for onboarding / Settings / sidebar, and the small
//! avatar/row pieces those surfaces reuse.
//!
//! The core [`native_code_core::cloud::CloudAccounts`] does all network and
//! Vault work; the UI never blocks on either. Tests inject a [`FakeCloud`].
use crate::primitives::{focus_ring, working_dots};
use crate::theme::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, Hsla, Role, SharedString, Stateful,
    Task, Window, div, prelude::*, px,
};
use native_code_core::cloud::{CloudAccounts, CloudProfile, CloudStatus};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) trait CloudClient: Send + Sync + 'static {
    fn status(&self) -> CloudStatus;
    /// Current status plus every future transition, so no state is missed.
    fn subscribe(&self) -> async_channel::Receiver<CloudStatus>;
    fn begin_sign_in(&self);
    fn cancel_sign_in(&self);
    fn sign_out(&self);
    /// Local-only re-read of the Vault (after unlocking, or opening Settings).
    fn reload(&self);
    fn account_url(&self) -> String;
}

impl CloudClient for CloudAccounts {
    fn status(&self) -> CloudStatus {
        CloudAccounts::status(self)
    }
    fn subscribe(&self) -> async_channel::Receiver<CloudStatus> {
        CloudAccounts::subscribe(self)
    }
    fn begin_sign_in(&self) {
        CloudAccounts::begin_sign_in(self);
    }
    fn cancel_sign_in(&self) {
        CloudAccounts::cancel_sign_in(self);
    }
    fn sign_out(&self) {
        let _ = CloudAccounts::sign_out(self);
    }
    fn reload(&self) {
        CloudAccounts::reload(self);
    }
    fn account_url(&self) -> String {
        CloudAccounts::account_url(self)
    }
}

/// Fallback when the process-wide service was not initialized (e.g. a test
/// shell without the account client injected). Still reports a clear error on
/// a sign-in attempt instead of pretending to connect.
pub(crate) struct NullCloud {
    status: Mutex<CloudStatus>,
    subscribers: Mutex<Vec<async_channel::Sender<CloudStatus>>>,
}

impl NullCloud {
    pub(crate) fn new() -> Self {
        Self {
            status: Mutex::new(CloudStatus::SignedOut),
            subscribers: Mutex::new(Vec::new()),
        }
    }
    fn set_status(&self, next: CloudStatus) {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        if *status == next {
            return;
        }
        *status = next.clone();
        let mut subscribers = self.subscribers.lock().unwrap_or_else(|e| e.into_inner());
        subscribers.retain(|sender| sender.try_send(next.clone()).is_ok());
    }
}

impl CloudClient for NullCloud {
    fn status(&self) -> CloudStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    fn subscribe(&self) -> async_channel::Receiver<CloudStatus> {
        let (sender, receiver) = async_channel::unbounded();
        let status = self.status();
        let _ = sender.try_send(status);
        self.subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(sender);
        receiver
    }
    fn begin_sign_in(&self) {
        self.set_status(CloudStatus::Error(
            "The Native Code account service is unavailable. Restart the app and try again.".into(),
        ));
    }
    fn cancel_sign_in(&self) {
        self.set_status(CloudStatus::SignedOut);
    }
    fn sign_out(&self) {
        self.set_status(CloudStatus::SignedOut);
    }
    fn reload(&self) {}
    fn account_url(&self) -> String {
        native_code_core::cloud::DEFAULT_ISSUER.to_owned()
    }
}

/// Test double: records calls and lets each test drive SignedOut → SigningIn →
/// SignedIn/Error deterministically.
#[cfg(test)]
pub(crate) struct FakeCloud {
    status: Mutex<CloudStatus>,
    subscribers: Mutex<Vec<async_channel::Sender<CloudStatus>>>,
    begins: AtomicUsize,
    cancels: AtomicUsize,
    sign_outs: AtomicUsize,
    reloads: AtomicUsize,
    account_url: String,
}

#[cfg(test)]
impl FakeCloud {
    pub(crate) fn new() -> Self {
        Self {
            status: Mutex::new(CloudStatus::SignedOut),
            subscribers: Mutex::new(Vec::new()),
            begins: AtomicUsize::new(0),
            cancels: AtomicUsize::new(0),
            sign_outs: AtomicUsize::new(0),
            reloads: AtomicUsize::new(0),
            account_url: "https://auth.example.test".into(),
        }
    }
    pub(crate) fn set_status(&self, next: CloudStatus) {
        let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
        *status = next.clone();
        let mut subscribers = self.subscribers.lock().unwrap_or_else(|e| e.into_inner());
        subscribers.retain(|sender| sender.try_send(next.clone()).is_ok());
    }
    pub(crate) fn complete_signed_in(&self, profile: CloudProfile) {
        let expiry = native_code_core::time::now_ms() as i64 + 3_600_000;
        self.set_status(CloudStatus::SignedIn(profile, expiry));
    }
    pub(crate) fn complete_error(&self, message: &str) {
        self.set_status(CloudStatus::Error(message.to_owned()));
    }
    pub(crate) fn begins(&self) -> usize {
        self.begins.load(Ordering::SeqCst)
    }
    pub(crate) fn cancels(&self) -> usize {
        self.cancels.load(Ordering::SeqCst)
    }
    pub(crate) fn sign_outs(&self) -> usize {
        self.sign_outs.load(Ordering::SeqCst)
    }
    pub(crate) fn reloads(&self) -> usize {
        self.reloads.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
impl CloudClient for FakeCloud {
    fn status(&self) -> CloudStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    fn subscribe(&self) -> async_channel::Receiver<CloudStatus> {
        let (sender, receiver) = async_channel::unbounded();
        let status = self.status();
        let _ = sender.try_send(status);
        self.subscribers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(sender);
        receiver
    }
    fn begin_sign_in(&self) {
        self.begins.fetch_add(1, Ordering::SeqCst);
        self.set_status(CloudStatus::SigningIn);
    }
    fn cancel_sign_in(&self) {
        self.cancels.fetch_add(1, Ordering::SeqCst);
        self.set_status(CloudStatus::SignedOut);
    }
    fn sign_out(&self) {
        self.sign_outs.fetch_add(1, Ordering::SeqCst);
        self.set_status(CloudStatus::SignedOut);
    }
    fn reload(&self) {
        self.reloads.fetch_add(1, Ordering::SeqCst);
    }
    fn account_url(&self) -> String {
        self.account_url.clone()
    }
}

/// The single GPUI entity shared by onboarding, Settings → Account and the
/// sidebar account rows. It mirrors the client status through its subscription
/// and notifies observers, so all three surfaces stay in sync.
pub(crate) struct CloudState {
    client: Arc<dyn CloudClient>,
    status: CloudStatus,
    _task: Option<Task<()>>,
}

impl CloudState {
    pub(crate) fn new(client: Arc<dyn CloudClient>, cx: &mut Context<Self>) -> Self {
        let status = client.status();
        let receiver = client.subscribe();
        let mut this = Self {
            client,
            status,
            _task: None,
        };
        let task = cx.spawn(async move |weak, cx| {
            while let Ok(next) = receiver.recv().await {
                if weak
                    .update(cx, |this, cx| {
                        if this.status != next {
                            this.status = next;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        this._task = Some(task);
        this
    }

    pub(crate) fn status(&self) -> &CloudStatus {
        &self.status
    }

    pub(crate) fn begin_sign_in(&mut self, cx: &mut Context<Self>) {
        self.client.begin_sign_in();
        self.sync(cx);
    }

    pub(crate) fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        self.client.cancel_sign_in();
        self.sync(cx);
    }

    pub(crate) fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.client.sign_out();
        self.sync(cx);
    }

    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.client.reload();
        self.sync(cx);
    }

    pub(crate) fn account_url(&self) -> String {
        self.client.account_url()
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let next = self.client.status();
        if self.status != next {
            self.status = next;
            cx.notify();
        }
    }
}

pub(crate) const PRIVACY_DOCS_URL: &str =
    "https://github.com/eSagraAI/native-code/blob/main/docs/PRIVACY.md";
pub(crate) const ACCOUNTS_DOCS_URL: &str =
    "https://github.com/eSagraAI/native-code/blob/main/docs/ACCOUNTS.md";

/// Premium brand tile for account cards: the Native Code mark on a soft
/// gradient plate with a hairline edge and a restrained drop shadow.
pub(crate) fn account_emblem(side: f32) -> AnyElement {
    let light = is_light();
    div()
        .size(px(side))
        .flex_shrink_0()
        .rounded(px((side * 0.3).round()))
        .border_1()
        .border_color(content(0.14))
        .bg(gpui::linear_gradient(
            145.,
            gpui::linear_color_stop(content(0.16), 0.),
            gpui::linear_color_stop(content(0.04), 1.),
        ))
        .shadow(vec![
            gpui::BoxShadow::new(px(0.), px(8.), black(if light { 0.1 } else { 0.3 }))
                .blur_radius(px(20.))
                .spread_radius(px(-8.)),
        ])
        .flex()
        .items_center()
        .justify_center()
        .child(
            gpui::svg()
                .path("native-code-mark-mono.svg")
                .size(px((side * 0.52).round()))
                .text_color(content(0.92)),
        )
        .into_any_element()
}

/// Error sibling of [`account_emblem`] for a failed sign-in state.
pub(crate) fn error_emblem(side: f32) -> AnyElement {
    div()
        .size(px(side))
        .flex_shrink_0()
        .rounded(px((side * 0.3).round()))
        .border_1()
        .border_color(status_fail().opacity(0.3))
        .bg(status_fail().opacity(0.12))
        .flex()
        .items_center()
        .justify_center()
        .child(icon("alert-circle", (side * 0.46).round()).text_color(status_fail()))
        .into_any_element()
}

/// Tiled spinner for hero headers: a quiet gradient plate around the rotating
/// glyph, with a stable selector for tests.
pub(crate) fn signing_tile(id: &'static str, side: f32) -> AnyElement {
    div()
        .debug_selector(move || id.into())
        .size(px(side))
        .flex_shrink_0()
        .rounded(px((side * 0.3).round()))
        .border_1()
        .border_color(content(0.11))
        .bg(gpui::linear_gradient(
            145.,
            gpui::linear_color_stop(content(0.11), 0.),
            gpui::linear_color_stop(content(0.03), 1.),
        ))
        .flex()
        .items_center()
        .justify_center()
        .child(signing_spinner(id, (side * 0.44).round()))
        .into_any_element()
}

/// Subtle rotating spinner shared by every "Signing in…" surface. The pulse
/// clock holds it still under reduced motion.
pub(crate) fn signing_spinner(id: &'static str, side: f32) -> AnyElement {
    crate::pulse::looping(
        id,
        Duration::from_millis(900),
        crate::pulse::Rate::Smooth,
        move |phase| {
            icon("refresh-cw", side)
                .text_color(content(0.78))
                .with_transformation(gpui::Transformation::rotate(gpui::percentage(phase)))
        },
    )
    .into_any_element()
}

/// Hero CTA used by onboarding and Settings → Account. `primary` follows the
/// active accent; the secondary form stays quiet on the hairline surface.
pub(crate) fn account_button(
    id: &'static str,
    label: impl Into<SharedString>,
    primary: bool,
    leading: Option<&'static str>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let (bg, ink) = primary_action(true);
    let leading = leading.map(|path| {
        let tint = if primary { ink } else { content(0.72) };
        icon(path, 14.).text_color(tint)
    });
    let base = div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .focus_visible(focus_ring)
        .h(px(34.))
        .px(px(14.))
        .flex_shrink_0()
        .rounded(px(10.))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .text_size(px(12.5))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer()
        .on_click(on_click)
        .when_some(leading, |d, leading| d.child(leading))
        .child(label);
    if primary {
        base.bg(bg)
            .text_color(ink)
            .border_color(gpui::transparent_black())
            .hover(move |s| s.bg(bg.opacity(0.88)))
    } else {
        base.bg(content(0.06))
            .text_color(content(0.84))
            .border_color(content(0.11))
            .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
    }
}

/// Shared heading row inside account cards: leading emblem/tile, title and
/// subtitle, plus an optional status pill on the right.
pub(crate) fn account_header(
    leading: AnyElement,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    badge: Option<AnyElement>,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(13.))
        .child(leading)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.5))
                        .line_height(px(19.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.96))
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(content(0.52))
                        .child(subtitle.into()),
                ),
        )
        .when_some(badge, |d, badge| {
            d.child(div().flex_shrink_0().child(badge))
        })
        .into_any_element()
}

/// One checked/quiet feature line inside an account card.
pub(crate) fn account_feature(icon_path: &'static str, text: &'static str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(9.))
        .child(icon(icon_path, 14.).text_color(content(0.5)))
        .child(
            div()
                .min_w_0()
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(content(0.62))
                .child(text),
        )
        .into_any_element()
}

/// Inline actionable error box shared by onboarding and Settings.
pub(crate) fn inline_error(id: &'static str, message: &str) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Alert)
        .flex()
        .items_start()
        .gap(px(9.))
        .rounded(px(10.))
        .border_1()
        .border_color(status_fail().opacity(0.24))
        .bg(status_fail().opacity(0.1))
        .px(px(12.))
        .py(px(10.))
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(content(0.88))
        .child(icon("alert-circle", 15.).text_color(status_fail()))
        .child(div().min_w_0().flex_1().child(message.to_owned()))
        .into_any_element()
}

fn status_dot(tint: Hsla, size: f32, ring: Hsla) -> AnyElement {
    div()
        .absolute()
        .right(px(-1.))
        .bottom(px(-1.))
        .size(px(size))
        .rounded_full()
        .bg(tint)
        .border_2()
        .border_color(ring)
        .into_any_element()
}

/// Ringed profile avatar with a signed-in status dot, for hero headers.
pub(crate) fn profile_avatar_ringed(
    profile: &CloudProfile,
    side: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let ring = background_base();
    div()
        .relative()
        .flex_shrink_0()
        .rounded_full()
        .p(px(2.))
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.04))
        .child(profile_avatar(profile, side, window, cx))
        .child(status_dot(status_ok(), (side * 0.22).max(9.), ring))
        .into_any_element()
}

/// Small round avatar for Settings and onboarding (loads the IdP picture when
/// present with an initials fallback).
pub(crate) fn profile_avatar(
    profile: &CloudProfile,
    side: f32,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    crate::inbox::avatar_image(
        "native-code",
        &profile.display_name(),
        profile.picture.as_deref().unwrap_or(""),
        side,
        window,
        cx,
    )
}

/// Lightweight initials circle for the sidebar (no image I/O).
pub(crate) fn initial_avatar(profile: &CloudProfile, side: f32) -> AnyElement {
    div()
        .size(px(side))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(content(0.14))
        .bg(gpui::linear_gradient(
            145.,
            gpui::linear_color_stop(content(0.2), 0.),
            gpui::linear_color_stop(content(0.08), 1.),
        ))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px((side * 0.42).max(9.)))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(content(0.92))
        .child(profile.initials())
        .into_any_element()
}

fn signing_in_dots(id: &'static str) -> crate::pulse::Looping {
    working_dots(id, content(0.65), 2.5, 2.)
}

/// Clickable account row for the sidebar/rail footers. `expanded` draws the
/// avatar + name/email label; the compact form is a single round button.
pub(crate) fn account_row(
    id: &'static str,
    status: &CloudStatus,
    expanded: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (profile, signing, signed_in, failed) = match status {
        CloudStatus::SignedIn(profile, _) => (Some(profile), false, true, false),
        CloudStatus::SigningIn => (None, true, false, false),
        CloudStatus::Error(_) => (None, false, false, true),
        CloudStatus::SignedOut => (None, false, false, false),
    };
    let ring = sidebar_surface();
    if !expanded {
        let face: AnyElement = if let Some(profile) = profile {
            div()
                .relative()
                .child(initial_avatar(profile, 24.))
                .child(status_dot(status_ok(), 8., ring))
                .into_any_element()
        } else if signing {
            signing_in_dots("account-row-dots").into_any_element()
        } else {
            let glyph = if failed {
                "alert-circle"
            } else {
                "account-user"
            };
            let tint = if failed { status_fail() } else { content(0.55) };
            icon(glyph, 18.).text_color(tint).into_any_element()
        };
        return div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(sidebar_account_label(status))
            .tab_index(0)
            .focus_visible(focus_ring)
            .cursor_pointer()
            .size(px(32.))
            .flex_shrink_0()
            .rounded(px(9.))
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.06))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(content(0.12)))
            .child(face)
            .on_click(on_click);
    }
    let leading: AnyElement = if let Some(profile) = profile {
        div()
            .relative()
            .flex_shrink_0()
            .child(initial_avatar(profile, 26.))
            .child(status_dot(status_ok(), 8., ring))
            .into_any_element()
    } else if signing {
        div()
            .size(px(26.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(signing_in_dots("sidebar-account-dots"))
            .into_any_element()
    } else {
        let glyph = if failed {
            "alert-circle"
        } else {
            "account-user"
        };
        let tint = if failed { status_fail() } else { content(0.52) };
        div()
            .size(px(26.))
            .flex_shrink_0()
            .rounded_full()
            .bg(content(0.07))
            .border_1()
            .border_color(content(0.1))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(glyph, 14.).text_color(tint))
            .into_any_element()
    };
    let (title, subtitle): (String, Option<String>) = match status {
        CloudStatus::SignedIn(profile, _) => (
            profile.display_name(),
            Some(profile.email.trim().to_owned()).filter(|email| !email.is_empty()),
        ),
        CloudStatus::SigningIn => (
            "Signing in…".into(),
            Some("Waiting for your browser".into()),
        ),
        CloudStatus::Error(_) => ("Sign in".into(), Some("Retry sign-in".into())),
        CloudStatus::SignedOut => ("Sign in".into(), Some("Optional · local-first".into())),
    };
    let aria = sidebar_account_label(status);
    let title_color = if signed_in { 0.92 } else { 0.72 };
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(aria)
        .tab_index(0)
        .focus_visible(focus_ring)
        .cursor_pointer()
        .group("sidebar-account-row")
        .min_w_0()
        .h(px(38.))
        .px(px(8.))
        .rounded(px(10.))
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .gap(px(9.))
        .text_color(content(title_color))
        .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
        .child(leading)
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .when_some(subtitle, |d, subtitle| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(content(0.42))
                            .child(subtitle),
                    )
                }),
        )
        .child(
            icon("chevron-right", 13.)
                .text_color(content(0.28))
                .group_hover("sidebar-account-row", |s| s.text_color(content(0.6))),
        )
        .on_click(on_click)
}

pub(crate) fn sidebar_account_label(status: &CloudStatus) -> String {
    match status {
        CloudStatus::SignedIn(profile, _) => format!(
            "Native Code account: {} ({})",
            profile.display_name(),
            profile.email
        ),
        CloudStatus::SigningIn => "Signing in to Native Code".into(),
        CloudStatus::Error(_) => "Sign in to Native Code account (retry)".into(),
        CloudStatus::SignedOut => "Sign in to Native Code account".into(),
    }
}
