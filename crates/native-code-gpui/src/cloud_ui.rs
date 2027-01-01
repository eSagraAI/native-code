//! Shared Native Code account UI: the client abstraction, one observably
//! shared status entity for onboarding / Settings / sidebar, and the small
//! avatar/row pieces those surfaces reuse.
//!
//! The core [`native_code_core::cloud::CloudAccounts`] does all network and
//! Vault work; the UI never blocks on either. Tests inject a [`FakeCloud`].
use crate::primitives::working_dots;
use crate::theme::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, Role, Stateful, Task, Window, div,
    prelude::*, px,
};
use native_code_core::cloud::{CloudAccounts, CloudProfile, CloudStatus};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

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
        .bg(content(0.12))
        .border_1()
        .border_color(content(0.1))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px((side * 0.42).max(9.)))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(content(0.82))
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
    let (profile, signing, signed_in) = match status {
        CloudStatus::SignedIn(profile, _) => (Some(profile), false, true),
        CloudStatus::SigningIn => (None, true, false),
        _ => (None, false, false),
    };
    if !expanded {
        let face: AnyElement = if let Some(profile) = profile {
            initial_avatar(profile, 22.)
        } else if signing {
            signing_in_dots("account-row-dots").into_any_element()
        } else {
            icon("account-user", 18.)
                .text_color(content(0.55))
                .into_any_element()
        };
        return div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(sidebar_account_label(status))
            .tab_index(0)
            .focus_visible(crate::primitives::focus_ring)
            .cursor_pointer()
            .size(px(32.))
            .flex_shrink_0()
            .rounded(px(9.))
            .bg(content(0.07))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(content(0.12)))
            .child(face)
            .on_click(on_click);
    }
    let leading: AnyElement = if let Some(profile) = profile {
        initial_avatar(profile, 24.)
    } else if signing {
        div()
            .size(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .child(signing_in_dots("sidebar-account-dots"))
            .into_any_element()
    } else {
        div()
            .size(px(24.))
            .flex_shrink_0()
            .rounded_full()
            .bg(content(0.07))
            .border_1()
            .border_color(content(0.08))
            .flex()
            .items_center()
            .justify_center()
            .child(icon("account-user", 14.).text_color(content(0.5)))
            .into_any_element()
    };
    let (title, subtitle): (String, Option<String>) = match status {
        CloudStatus::SignedIn(profile, _) => (
            profile.display_name(),
            Some(profile.email.trim().to_owned()).filter(|email| !email.is_empty()),
        ),
        CloudStatus::SigningIn => ("Signing in…".into(), None),
        CloudStatus::Error(_) => ("Sign in".into(), None),
        CloudStatus::SignedOut => ("Sign in".into(), None),
    };
    let aria = sidebar_account_label(status);
    let title_color = if signed_in { 0.9 } else { 0.62 };
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(aria)
        .tab_index(0)
        .focus_visible(crate::primitives::focus_ring)
        .cursor_pointer()
        .min_w_0()
        .h(px(36.))
        .px(px(8.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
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
                .when_some(subtitle, |d, email| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(content(0.42))
                            .child(email),
                    )
                }),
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
