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
use native_code_core::cloud::{
    CloudAccounts, CloudProfile, CloudStatus, LocalProfile, LocalProfileStore, mask_email,
};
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
        // The issuer revocation can wait up to the short revoke timeout, so
        // never run sign-out on the UI thread. Status changes propagate
        // through the subscription like every other cloud transition.
        let accounts = self.clone();
        let _ = std::thread::Builder::new()
            .name("nc-cloud-sign-out".into())
            .spawn(move || {
                let _ = CloudAccounts::sign_out(&accounts);
            });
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
    /// App data folder that holds the local profile overrides (`profile.json`
    /// and `avatars/`); `None` in tests without a data folder.
    profile_root: Option<std::path::PathBuf>,
    profile: LocalProfile,
    /// Whether the full email may be shown; hidden by default.
    show_email: bool,
}

impl CloudState {
    pub(crate) fn new(client: Arc<dyn CloudClient>, cx: &mut Context<Self>) -> Self {
        let status = client.status();
        let receiver = client.subscribe();
        let mut this = Self {
            client,
            status,
            _task: None,
            profile_root: None,
            profile: LocalProfile::default(),
            show_email: false,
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

    /// Points the shared state at the app data folder holding the local
    /// profile overrides and loads them.
    pub(crate) fn set_profile_root(
        &mut self,
        root: Option<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.profile_root = root;
        self.profile = self.profile_store().map(|s| s.load()).unwrap_or_default();
        self.show_email = self.profile.show_email;
        cx.notify();
    }

    fn profile_store(&self) -> Option<LocalProfileStore> {
        self.profile_root
            .as_ref()
            .map(|root| LocalProfileStore::new(root.clone()))
    }

    /// Local overrides (display name, avatar) applied on top of the IdP profile.
    pub(crate) fn profile(&self) -> &LocalProfile {
        &self.profile
    }

    /// The visible name: local override when set, otherwise the IdP name.
    pub(crate) fn visible_name(&self, profile: &CloudProfile) -> String {
        self.profile.visible_name(profile)
    }

    /// The visible picture: local avatar file, then IdP URL, then `None`.
    pub(crate) fn visible_picture(&self, profile: &CloudProfile) -> Option<String> {
        self.profile.visible_picture(profile)
    }

    /// Initials for the visible name (local override wins).
    pub(crate) fn visible_initials(&self, profile: &CloudProfile) -> String {
        self.profile.visible_initials(profile)
    }

    /// Whether the full email is currently allowed on every account surface.
    pub(crate) fn show_email(&self) -> bool {
        self.show_email
    }

    /// Toggles the persisted "Show email" preference (default hidden).
    pub(crate) fn set_show_email(&mut self, show: bool, cx: &mut Context<Self>) {
        if self.show_email == show {
            return;
        }
        if let Some(store) = self.profile_store()
            && let Ok(profile) = store.set_show_email(show)
        {
            self.profile = profile;
        }
        self.show_email = show;
        cx.notify();
    }

    pub(crate) fn profile_root(&self) -> Option<std::path::PathBuf> {
        self.profile_root.clone()
    }

    /// The signed-in profile as every surface draws it (local overrides
    /// applied, email masked unless "Show email" is on).
    pub(crate) fn visible(&self) -> Option<VisibleProfile> {
        self.status
            .profile()
            .map(|profile| VisibleProfile::resolve(profile, self))
    }

    /// Saves a display-name override (empty clears it, so the IdP name shows).
    pub(crate) fn set_display_name(
        &mut self,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(store) = self.profile_store() else {
            let normalized = native_code_core::cloud::normalize_display_name(raw)?;
            self.profile.display_name = normalized;
            cx.notify();
            return Ok(());
        };
        let (profile, _) = store.set_display_name(raw)?;
        self.profile = profile;
        cx.notify();
        Ok(())
    }

    /// Copies a chosen image into `avatars/` and activates it.
    pub(crate) fn set_avatar(
        &mut self,
        source: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(store) = self.profile_store() else {
            return Err("The app data folder is unavailable on this machine.".into());
        };
        self.profile = store.install_avatar(source)?;
        cx.notify();
        Ok(())
    }

    /// Clears the local avatar so the IdP picture or initials show again.
    pub(crate) fn remove_avatar(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let Some(store) = self.profile_store() else {
            self.profile.avatar_path = None;
            cx.notify();
            return Ok(());
        };
        self.profile = store.remove_avatar()?;
        cx.notify();
        Ok(())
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

/// Resolved visible identity for the signed-in profile: the local overrides
/// applied on top of the IdP profile. Every account surface renders from this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VisibleProfile {
    pub name: String,
    pub initials: String,
    /// Local avatar file, the IdP picture URL, or `None` for initials.
    pub picture: Option<String>,
    /// True when `picture` points at a local file (not an IdP URL).
    pub local_avatar: bool,
    pub email: String,
    pub masked_email: String,
    pub show_email: bool,
}

impl VisibleProfile {
    /// Identity without any local overrides (used when the shared state is
    /// absent, e.g. an onboarding view without a cloud entity).
    pub(crate) fn without_overrides(profile: &CloudProfile) -> Self {
        let email = profile.email.trim().to_owned();
        Self {
            name: profile.display_name(),
            initials: profile.initials(),
            picture: profile
                .picture
                .as_deref()
                .map(str::trim)
                .filter(|url| !url.is_empty())
                .map(str::to_owned),
            local_avatar: false,
            masked_email: mask_email(&email),
            email,
            show_email: false,
        }
    }

    pub(crate) fn resolve(profile: &CloudProfile, state: &CloudState) -> Self {
        let email = profile.email.trim().to_owned();
        let show_email = state.show_email();
        let masked_email = mask_email(&email);
        let picture = state.visible_picture(profile);
        let local_avatar = state.profile().has_local_avatar();
        Self {
            name: state.visible_name(profile),
            initials: state.visible_initials(profile),
            picture,
            local_avatar,
            email: email.clone(),
            masked_email,
            show_email,
        }
    }

    /// The email as shown on account surfaces: masked unless the user turned
    /// "Show email" on. Empty when the IdP gave no email.
    pub(crate) fn email_text(&self) -> String {
        if self.email.is_empty() {
            return String::new();
        }
        if self.show_email {
            self.email.clone()
        } else {
            self.masked_email.clone()
        }
    }

    /// Accessible/tooltip copy: never carries the full email unless shown.
    pub(crate) fn accessible_email(&self) -> String {
        self.email_text()
    }
}

/// Ringed profile avatar with a signed-in status dot, for hero headers.
pub(crate) fn profile_avatar_ringed(visible: &VisibleProfile, side: f32) -> AnyElement {
    let ring = background_base();
    div()
        .relative()
        .flex_shrink_0()
        .rounded_full()
        .p(px(2.))
        .border_1()
        .border_color(content(0.12))
        .bg(content(0.04))
        .child(profile_avatar(visible, side))
        .child(status_dot(status_ok(), (side * 0.22).max(9.), ring))
        .into_any_element()
}

/// Small round avatar for Settings and onboarding: the local photo, the IdP
/// picture when present, or initials of the visible name.
pub(crate) fn profile_avatar(visible: &VisibleProfile, side: f32) -> AnyElement {
    let Some(picture) = visible.picture.as_deref() else {
        return initial_avatar(visible, side);
    };
    let source: gpui::ImageSource = if visible.local_avatar {
        std::path::PathBuf::from(picture).into()
    } else {
        picture.into()
    };
    let fallback = visible.clone();
    gpui::img(source)
        .size(px(side))
        .flex_shrink_0()
        .rounded_full()
        .object_fit(gpui::ObjectFit::Cover)
        .with_fallback(move || initial_avatar(&fallback, side))
        .into_any_element()
}

/// Lightweight initials circle for the sidebar and avatar fallback (no I/O).
pub(crate) fn initial_avatar(visible: &VisibleProfile, side: f32) -> AnyElement {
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
        .child(visible.initials.clone())
        .into_any_element()
}

fn signing_in_dots(id: &'static str) -> crate::pulse::Looping {
    working_dots(id, content(0.65), 2.5, 2.)
}

/// Clickable account row for the sidebar/rail footers. `expanded` draws the
/// avatar + name/email label plus the reveal/hide button; the compact form is
/// a single round button. `visible` is `Some` only when signed in.
pub(crate) fn account_row(
    id: &'static str,
    status: &CloudStatus,
    visible: Option<&VisibleProfile>,
    expanded: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_toggle_email: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
) -> Stateful<Div> {
    let signing = matches!(status, CloudStatus::SigningIn);
    let failed = matches!(status, CloudStatus::Error(_));
    let signed_in = visible.is_some();
    let ring = sidebar_surface();
    let label = sidebar_account_label(status, visible);
    if !expanded {
        let face: AnyElement = if let Some(visible) = visible {
            div()
                .relative()
                .child(profile_avatar(visible, 24.))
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
            .aria_label(label)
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
    let leading: AnyElement = if let Some(visible) = visible {
        div()
            .relative()
            .flex_shrink_0()
            .child(profile_avatar(visible, 26.))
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
    let (title, subtitle): (String, Option<String>) = match (visible, status) {
        (Some(visible), _) => {
            let email = visible.email_text();
            (visible.name.clone(), (!email.is_empty()).then_some(email))
        }
        (None, CloudStatus::SigningIn) => (
            "Signing in…".into(),
            Some("Waiting for your browser".into()),
        ),
        (None, CloudStatus::Error(_)) => ("Sign in".into(), Some("Retry sign-in".into())),
        (None, _) => ("Sign in".into(), Some("Optional · local-first".into())),
    };
    let title_color = if signed_in { 0.92 } else { 0.72 };
    let reveal = on_toggle_email.filter(|_| visible.is_some()).map(|toggle| {
        let shown = visible.is_some_and(|visible| visible.show_email);
        let icon_path = if shown { "eye-off" } else { "eye" };
        let tooltip = if shown { "Hide email" } else { "Show email" };
        div()
            .id("sidebar-account-email-toggle")
            .debug_selector(|| "sidebar-account-email-toggle".into())
            .role(Role::Button)
            .aria_label(tooltip)
            .aria_toggled(if shown {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .tab_index(0)
            .focus_visible(focus_ring)
            .size(px(24.))
            .flex_shrink_0()
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(content(0.1)))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(icon(icon_path, 13.).text_color(content(0.42)))
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                toggle(event, window, cx);
            })
    });
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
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
                            .debug_selector(|| "sidebar-account-email".into())
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(content(0.42))
                            .child(subtitle),
                    )
                }),
        )
        .children(reveal)
        .child(
            icon("chevron-right", 13.)
                .text_color(content(0.28))
                .group_hover("sidebar-account-row", |s| s.text_color(content(0.6))),
        )
        .on_click(on_click)
}

/// Accessible label for the account row/rail button. The email is masked
/// unless the user turned "Show email" on, so the label never leaks it.
pub(crate) fn sidebar_account_label(
    status: &CloudStatus,
    visible: Option<&VisibleProfile>,
) -> String {
    match (status, visible) {
        (CloudStatus::SignedIn(_, _), Some(visible)) => {
            let email = visible.accessible_email();
            if email.is_empty() {
                format!("Native Code account: {}", visible.name)
            } else {
                format!("Native Code account: {} ({email})", visible.name)
            }
        }
        (CloudStatus::SigningIn, _) => "Sign in to Native Code".into(),
        (CloudStatus::Error(_), _) => "Sign in to Native Code account (retry)".into(),
        _ => "Sign in to Native Code account".into(),
    }
}
