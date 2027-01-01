//! Settings → Account: optional Native Code account sign-in, profile, sign-out
//! and the local-first privacy copy. All network/Vault work lives in the core
//! service; this page only reads the shared [`CloudState`] entity and sends
//! intents to it, so onboarding and the sidebar stay in sync.
//!
//! Signed in, the page resolves the visible identity (local name/avatar
//! overrides on top of the IdP profile), keeps the email masked unless
//! "Show email" is on, and lets the person edit name and photo locally with
//! Save/Cancel. The IdP profile is never mutated.
use super::super::widgets::{field, note, secondary_button, status_badge, titled};
use super::super::{Section, SettingsView};
use crate::cloud_ui::{
    ACCOUNTS_DOCS_URL, CloudState, PRIVACY_DOCS_URL, VisibleProfile, account_button,
    account_emblem, account_feature, account_header, error_emblem, inline_error,
    profile_avatar_ringed, signing_tile,
};
use crate::input::Input;
use crate::primitives::focus_ring;
use crate::theme::*;
use gpui::{
    AnyElement, Context, Entity, FontWeight, PathPromptOptions, Role, Task, Window, div,
    prelude::*, px,
};
use native_code_core::cloud::{CloudProfile, CloudStatus, normalize_display_name, validate_avatar};
use std::path::PathBuf;

/// Editing state for the signed-in profile. Both the name and the photo are
/// staged here and committed together on Save; Cancel discards them.
#[derive(Default)]
pub(crate) struct AccountState {
    /// Name input, created when the signed-in page first draws.
    pub name_input: Option<Entity<Input>>,
    pub editing: bool,
    pub draft_name: String,
    /// New photo chosen in the native dialog, staged until Save.
    pub draft_avatar: Option<PathBuf>,
    /// The person asked to drop the local photo on Save.
    pub draft_remove_avatar: bool,
    /// Inline feedback under the edit form: (message, is_error).
    pub feedback: Option<(String, bool)>,
    pub generation: u64,
    pub task: Option<Task<()>>,
}

impl AccountState {
    pub(crate) fn begin_edit(&mut self, visible: &VisibleProfile) {
        self.editing = true;
        self.draft_name = visible.name.clone();
        self.draft_avatar = None;
        self.draft_remove_avatar = false;
        self.feedback = None;
    }

    pub(crate) fn cancel_edit(&mut self) {
        self.editing = false;
        self.draft_name.clear();
        self.draft_avatar = None;
        self.draft_remove_avatar = false;
        self.feedback = None;
    }

    pub(crate) fn reset(&mut self) {
        self.generation += 1;
        self.task = None;
        self.editing = false;
        self.draft_name.clear();
        self.draft_avatar = None;
        self.draft_remove_avatar = false;
        self.feedback = None;
    }

    /// The identity as the hero should preview it while editing.
    pub(crate) fn preview(
        &self,
        visible: &VisibleProfile,
        profile: &CloudProfile,
    ) -> VisibleProfile {
        if !self.editing {
            return visible.clone();
        }
        let trimmed = self.draft_name.trim();
        let name = if trimmed.is_empty() {
            profile.display_name()
        } else {
            trimmed.to_owned()
        };
        let initials = if trimmed.is_empty() {
            profile.initials()
        } else {
            native_code_core::cloud::LocalProfile {
                display_name: Some(name.clone()),
                ..Default::default()
            }
            .visible_initials(profile)
        };
        let (picture, local_avatar) = if let Some(path) = &self.draft_avatar {
            (Some(path.to_string_lossy().into_owned()), true)
        } else if self.draft_remove_avatar {
            (
                profile
                    .picture
                    .as_deref()
                    .map(str::trim)
                    .filter(|url| !url.is_empty())
                    .map(str::to_owned),
                false,
            )
        } else {
            (visible.picture.clone(), visible.local_avatar)
        };
        VisibleProfile {
            name,
            initials,
            picture,
            local_avatar,
            email: visible.email.clone(),
            masked_email: visible.masked_email.clone(),
            show_email: visible.show_email,
        }
    }
}

/// A soft gradient wash at the top of an account card, matching the onboarding
/// card and keeping the settings card's hairline surface intact.
fn card_wash() -> gpui::Div {
    div()
        .px_4()
        .pt(px(16.))
        .pb(px(16.))
        .bg(gpui::linear_gradient(
            135.,
            gpui::linear_color_stop(content(0.075), 0.),
            gpui::linear_color_stop(content(0.018), 1.),
        ))
        .flex()
        .flex_col()
        .gap(px(14.))
}

impl SettingsView {
    fn account_cloud(&self) -> Option<gpui::Entity<CloudState>> {
        self.cloud.clone()
    }

    fn account_begin_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Some(cloud) = self.account_cloud() {
            cloud.update(cx, |cloud, cx| cloud.begin_sign_in(cx));
        }
    }

    fn account_cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(cloud) = self.account_cloud() {
            cloud.update(cx, |cloud, cx| cloud.cancel_sign_in(cx));
        }
    }

    fn account_sign_out(&mut self, cx: &mut Context<Self>) {
        if let Some(cloud) = self.account_cloud() {
            cloud.update(cx, |cloud, cx| cloud.sign_out(cx));
        }
    }

    fn account_toggle_email(&mut self, cx: &mut Context<Self>) {
        let Some(cloud) = self.account_cloud() else {
            return;
        };
        let show = !cloud.read(cx).show_email();
        cloud.update(cx, |cloud, cx| cloud.set_show_email(show, cx));
        cx.notify();
    }

    fn account_begin_edit(&mut self, cx: &mut Context<Self>) {
        let Some(cloud) = self.account_cloud() else {
            return;
        };
        let Some(visible) = cloud.read(cx).visible() else {
            return;
        };
        self.account.begin_edit(&visible);
        let input = self.account_name_input(&visible, cx);
        input.update(cx, |input, cx| {
            input.set_text(self.account.draft_name.clone(), cx)
        });
        cx.notify();
    }

    fn account_cancel_edit(&mut self, cx: &mut Context<Self>) {
        self.account.cancel_edit();
        cx.notify();
    }

    /// The single-line name field, seeded with the visible name.
    fn account_name_input(
        &mut self,
        visible: &VisibleProfile,
        cx: &mut Context<Self>,
    ) -> Entity<Input> {
        if let Some(input) = &self.account.name_input {
            return input.clone();
        }
        let initial = visible.name.clone();
        let input = cx.new(|cx| {
            let mut input = Input::field(
                "Display name",
                "Your name (leave empty to use your account name)",
                content(0.35),
                cx,
            );
            input.set_font_size(12.);
            input.set_text(initial, cx);
            input
        });
        self.account.name_input = Some(input.clone());
        input
    }

    /// Opens the native file dialog for a profile photo and stages the choice
    /// once it passes validation (PNG/JPEG/WebP, ≤ 10 MB, real image).
    fn account_choose_photo(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a profile photo".into()),
        });
        self.account.generation += 1;
        let generation = self.account.generation;
        self.account.feedback = None;
        cx.notify();
        let work = cx.spawn(async move |this, cx| {
            let outcome = match prompt.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => {
                        let checked = path.clone();
                        cx.background_executor()
                            .spawn(async move { validate_avatar(&checked).map(|_| checked) })
                            .await
                    }
                    None => return,
                },
                Ok(Ok(None)) => return,
                Ok(Err(error)) => Err(format!("The photo dialog failed: {error}")),
                Err(_) => return,
            };
            let _ = this.update(cx, |this, cx| {
                if this.account.generation != generation {
                    return;
                }
                match outcome {
                    Ok(path) => {
                        this.account.draft_avatar = Some(path);
                        this.account.draft_remove_avatar = false;
                        this.account.feedback = None;
                    }
                    Err(error) => this.account.feedback = Some((error, true)),
                }
                cx.notify();
            });
        });
        self.account.task = Some(work);
    }

    /// Drops the staged photo and stages removal of the local avatar; the
    /// preview falls back to the IdP photo or initials.
    fn account_remove_photo(&mut self, cx: &mut Context<Self>) {
        self.account.draft_avatar = None;
        self.account.draft_remove_avatar = true;
        self.account.feedback = None;
        cx.notify();
    }

    /// Commits the staged name and photo to the local profile store. The IdP
    /// profile is never mutated.
    fn account_save_profile(&mut self, profile: &CloudProfile, cx: &mut Context<Self>) {
        let Some(cloud) = self.account_cloud() else {
            return;
        };
        // The input entity is the source of truth while editing; draft_name
        // only seeds it when the editor opens.
        let raw = self
            .account
            .name_input
            .as_ref()
            .map(|input| input.read(cx).content.to_string())
            .unwrap_or_else(|| self.account.draft_name.clone());
        let normalized = match normalize_display_name(&raw) {
            Ok(name) => name,
            Err(error) => {
                self.account.feedback = Some((error, true));
                cx.notify();
                return;
            }
        };
        // Typing the IdP name (or clearing the field) means "no override".
        let idp_name = profile.display_name();
        let store_name = match normalized.as_deref() {
            Some(name) if name != idp_name => name.to_owned(),
            _ => String::new(),
        };
        if let Err(error) = cloud.update(cx, |cloud, cx| cloud.set_display_name(&store_name, cx)) {
            self.account.feedback = Some((error, true));
            cx.notify();
            return;
        }
        if let Some(path) = self.account.draft_avatar.take() {
            if let Err(error) = cloud.update(cx, |cloud, cx| cloud.set_avatar(&path, cx)) {
                self.account.draft_avatar = Some(path);
                self.account.feedback = Some((error, true));
                cx.notify();
                return;
            }
        } else if self.account.draft_remove_avatar
            && let Err(error) = cloud.update(cx, |cloud, cx| cloud.remove_avatar(cx))
        {
            self.account.feedback = Some((error, true));
            cx.notify();
            return;
        }
        self.account.cancel_edit();
        self.account.feedback = Some(("Profile updated.".into(), false));
        cx.notify();
    }

    /// Re-reads the Vault when Settings → Account opens (e.g. after unlocking
    /// the Vault) and lets a near-expiry session refresh off the UI thread.
    pub(in crate::settings) fn watch_account(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Account {
            return;
        }
        if let Some(cloud) = self.account_cloud() {
            // Settings tests and shells without the startup hook still need
            // the local profile store: default it to the configured data dir.
            if cloud.read(cx).profile_root().is_none()
                && let Some(root) = self.ctx.data_dir.clone()
            {
                cloud.update(cx, |cloud, cx| cloud.set_profile_root(Some(root), cx));
            }
            if !matches!(cloud.read(cx).status(), CloudStatus::SigningIn) {
                cloud.update(cx, |cloud, cx| cloud.reload(cx));
            }
        }
    }

    /// Leaving Account drops any staged edit and the name field so the next
    /// visit starts from the stored profile.
    pub(in crate::settings) fn leave_account(&mut self, cx: &mut Context<Self>) {
        self.account.reset();
        if let Some(input) = self.account.name_input.take() {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
        cx.notify();
    }

    fn account_privacy_links(&self) -> AnyElement {
        div()
            .px_4()
            .pb(px(14.))
            .pt(px(2.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                secondary_button("account-privacy-link", "Privacy docs", false, false)
                    .debug_selector(|| "account-privacy-link".into())
                    .on_click(|_, _, cx| cx.open_url(PRIVACY_DOCS_URL)),
            )
            .child(
                secondary_button("account-docs-link", "How accounts work", false, false)
                    .debug_selector(|| "account-docs-link".into())
                    .on_click(|_, _, cx| cx.open_url(ACCOUNTS_DOCS_URL)),
            )
            .into_any_element()
    }

    fn account_local_row(&self) -> AnyElement {
        self.row(
            Some("account-local-row"),
            false,
            titled(
                "Local by default",
                "No account is required to use Native Code. You can sign in or out at any time from Settings → Account; the sidebar and first-run screen offer the same choice.",
            ),
            None,
            vec![],
        )
    }

    /// The email row: the masked address plus the "Show email" switch.
    fn account_email_control(
        &mut self,
        visible: &VisibleProfile,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shown = visible.show_email;
        let email = visible.email_text();
        let toggle = div()
            .id("account-email-toggle")
            .debug_selector(|| "account-email-toggle".into())
            .role(Role::Switch)
            .aria_label("Show email")
            .aria_toggled(if shown {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .tab_index(0)
            .focus_visible(focus_ring)
            .cursor_pointer()
            .h(px(22.))
            .px(px(9.))
            .rounded_full()
            .border_1()
            .border_color(content(0.12))
            .bg(content(if shown { 0.14 } else { 0.05 }))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .line_height(px(15.))
            .text_color(content(0.82))
            .hover(|s| s.bg(content(0.12)))
            .child(icon(if shown { "eye-off" } else { "eye" }, 13.).text_color(content(0.62)))
            .child("Show email")
            .on_click(cx.listener(|this, _, _, cx| this.account_toggle_email(cx)));
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(
                div()
                    .debug_selector(|| "account-email".into())
                    .text_size(px(12.5))
                    .line_height(px(17.))
                    .text_color(content(0.78))
                    .child(email),
            )
            .child(toggle)
            .into_any_element()
    }

    /// The "Edit profile" section: staged name + photo with Save/Cancel.
    fn account_edit_section(
        &mut self,
        profile: &CloudProfile,
        preview: &VisibleProfile,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.account.editing {
            return div()
                .debug_selector(|| "account-edit-closed".into())
                .flex()
                .flex_col()
                .gap(px(10.))
                .px_4()
                .py(px(14.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.))
                        .child(
                            div()
                                .min_w(px(160.))
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .line_height(px(18.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(content(0.95))
                                        .child("Edit profile"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .line_height(px(17.))
                                        .text_color(content(0.5))
                                        .child(
                                            "Change the name and photo shown in Native Code. Stored only on this PC; your sign-in identity stays the same.",
                                        ),
                                ),
                        )
                        .child(
                            secondary_button("account-edit-profile", "Edit profile", false, false)
                                .debug_selector(|| "account-edit-profile".into())
                                .on_click(cx.listener(|this, _, _, cx| this.account_begin_edit(cx))),
                        ),
                )
                .into_any_element();
        }
        let input = self.account_name_input(preview, cx);
        let name_field = div()
            .min_w(px(220.))
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(content(0.65))
                    .child("Display name"),
            )
            .child(
                field(input)
                    .debug_selector(|| "account-name-field".into())
                    .w_full()
                    .h(px(34.)),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(content(0.42))
                    .child("1–60 characters. Leave empty to use your account name."),
            );
        let has_local_avatar = self
            .account_cloud()
            .is_some_and(|cloud| cloud.read(cx).profile().has_local_avatar());
        let can_remove = self.account.draft_avatar.is_some()
            || self.account.draft_remove_avatar
            || has_local_avatar;
        let photo_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                secondary_button("account-change-photo", "Change photo", false, false)
                    .debug_selector(|| "account-change-photo".into())
                    .on_click(cx.listener(|this, _, _, cx| this.account_choose_photo(cx))),
            )
            .child(
                secondary_button("account-remove-photo", "Remove photo", true, !can_remove)
                    .debug_selector(|| "account-remove-photo".into())
                    .when(can_remove, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.account_remove_photo(cx)))
                    }),
            );
        let mut body = div()
            .debug_selector(|| "account-edit-form".into())
            .flex()
            .flex_col()
            .gap(px(14.))
            .px_4()
            .py(px(14.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_start()
                    .gap(px(14.))
                    .child(profile_avatar_ringed(preview, 56.))
                    .child(
                        div()
                            .min_w(px(200.))
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .child(name_field)
                            .child(photo_controls),
                    ),
            );
        if let Some((message, is_error)) = &self.account.feedback {
            body = body.child(if *is_error {
                inline_error("account-edit-error", message)
            } else {
                div()
                    .debug_selector(|| "account-edit-notice".into())
                    .rounded(px(10.))
                    .border_1()
                    .border_color(status_ok().opacity(0.24))
                    .bg(status_ok().opacity(0.1))
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.88))
                    .child(message.clone())
                    .into_any_element()
            });
        }
        body.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .child(
                    secondary_button("account-edit-cancel", "Cancel", false, false)
                        .debug_selector(|| "account-edit-cancel".into())
                        .on_click(cx.listener(|this, _, _, cx| this.account_cancel_edit(cx))),
                )
                .child(
                    secondary_button("account-edit-save", "Save", false, false)
                        .debug_selector(|| "account-edit-save".into())
                        .on_click({
                            let profile = profile.clone();
                            cx.listener(move |this, _, _, cx| {
                                this.account_save_profile(&profile, cx)
                            })
                        }),
                ),
        )
        .into_any_element()
    }

    fn account_signed_in_page(
        &mut self,
        profile: &native_code_core::cloud::CloudProfile,
        account_url: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let visible = self
            .account_cloud()
            .and_then(|cloud| cloud.read(cx).visible())
            .unwrap_or_else(|| VisibleProfile::without_overrides(profile));
        if self.account.editing
            && let Some(input) = &self.account.name_input
        {
            self.account.draft_name = input.read(cx).content.to_string();
        }
        let preview = self.account.preview(&visible, profile);
        let avatar = profile_avatar_ringed(&preview, 56.);
        let email = preview.email_text();
        let subtitle = if email.is_empty() {
            format!("Subject {}", profile.sub)
        } else {
            "Native Code account".to_owned()
        };
        let mut controls = Vec::new();
        if !account_url.trim().is_empty() {
            let url = account_url.trim().to_owned();
            controls.push(
                account_button(
                    "account-manage",
                    "Manage account",
                    false,
                    Some("external-link"),
                    move |_, _, cx| cx.open_url(&url),
                )
                .debug_selector(|| "account-manage".into())
                .into_any_element(),
            );
        }
        controls.push(
            account_button(
                "account-signout",
                "Sign out",
                false,
                Some("logout-01"),
                cx.listener(|this, _, _, cx| this.account_sign_out(cx)),
            )
            .debug_selector(|| "account-signout".into())
            .into_any_element(),
        );
        let email_control = self.account_email_control(&preview, cx);
        let edit_section = self.account_edit_section(profile, &preview, cx);
        let mut header = card_wash()
            .debug_selector(|| "settings-row-account-profile".into())
            .gap(px(10.))
            .pb(px(14.))
            .child(account_header(
                avatar,
                preview.name.clone(),
                subtitle,
                Some(status_badge("Signed in", status_ok(), true)),
            ))
            .child(email_control);
        if !profile.sub.trim().is_empty() {
            header = header.child(
                div()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(content(0.38))
                    .child(format!("Subject {}", profile.short_sub())),
            );
        }
        let profile_block = header.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .children(controls),
        );
        let edit_block = div()
            .border_t_1()
            .border_color(content(0.06))
            .child(edit_section)
            .into_any_element();
        let relay_row = self.row(
            Some("account-relay"),
            false,
            titled(
                "Connect your machines",
                "Your account enables the Native Code relay between your machines and device management. The relay and machine tunneling ship in the next update.",
            ),
            Some(
                "Signing in only identifies you to the identity provider; nothing about your chats, usage or files is sent."
                    .into(),
            ),
            vec![],
        );
        let session_row = self.row(
            Some("account-session"),
            false,
            titled(
                "Sign out",
                "Removes the account tokens stored in the encrypted Vault on this PC. Local features keep working without an account.",
            ),
            None,
            vec![status_badge("Local-first", content(0.55), true)],
        );
        let mut page = vec![self.group(
            Some("account-signed-in"),
            true,
            titled("Your account", "Local-first, optional."),
            None,
            None,
            vec![
                profile_block.into_any_element(),
                edit_block,
                relay_row,
                session_row,
            ],
        )];
        page.push(
            self.lead(vec![
                note(
                    "Tokens live only in the Vault, never in plaintext files or logs. Local features never depend on an account.",
                ),
                self.account_privacy_links(),
            ]),
        );
        page
    }

    pub(in crate::settings) fn account_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(cloud) = self.account_cloud() else {
            return vec![self.lead(vec![note(
                "The Native Code account service is unavailable on this PC. Local features keep working.",
            )])];
        };
        let status = cloud.read(cx).status().clone();
        let account_url = cloud.read(cx).account_url();
        match status {
            CloudStatus::SignedIn(profile, _) => {
                self.account_signed_in_page(&profile, account_url, window, cx)
            }
            CloudStatus::SigningIn => {
                let cancel = account_button(
                    "account-cancel",
                    "Cancel",
                    false,
                    None,
                    cx.listener(|this, _, _, cx| this.account_cancel(cx)),
                )
                .debug_selector(|| "account-cancel".into());
                let waiting = self.row_with(
                    Some("account-waiting"),
                    true,
                    Some(signing_tile("account-signin-spinner", 46.)),
                    titled(
                        "Waiting for your browser…",
                        "Finish signing in on the page that opened in your browser. This window updates on its own; close the tab when you are done.",
                    ),
                    Some(
                        "The hosted login page offers Google and GitHub through the Native Code identity provider. If no tab opened, cancel and try again."
                            .into(),
                    ),
                    vec![
                        status_badge("Signing in", content(0.7), true),
                        cancel.into_any_element(),
                    ],
                );
                vec![self.group(
                    Some("account-signin-progress"),
                    true,
                    titled(
                        "Signing in",
                        "Native Code is waiting for the identity provider.",
                    ),
                    None,
                    None,
                    vec![waiting, self.account_privacy_links()],
                )]
            }
            CloudStatus::SignedOut | CloudStatus::Error(_) => {
                let error = status.error().map(str::to_owned);
                let label = if error.is_some() {
                    "Try again"
                } else {
                    "Sign in"
                };
                let sign_in = account_button(
                    "account-signin",
                    label,
                    true,
                    Some("login-01"),
                    cx.listener(|this, _, _, cx| this.account_begin_sign_in(cx)),
                )
                .debug_selector(|| "account-signin".into());
                let mut hero = card_wash();
                if let Some(error) = &error {
                    hero = hero
                        .child(account_header(
                            error_emblem(46.),
                            "Sign-in didn't finish",
                            "Nothing changed on this PC. Retry, or keep using Native Code locally.",
                            Some(status_badge("Action needed", status_fail(), true)),
                        ))
                        .child(inline_error("account-error", error))
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.5))
                                .child(
                                    "Every local feature keeps working without an account. Retrying opens a fresh tab in your browser.",
                                ),
                        );
                } else {
                    hero = hero
                        .child(account_header(
                            account_emblem(48.),
                            "Native Code account",
                            "Local-first and optional. Sign in to connect your machines.",
                            Some(status_badge("Local mode", content(0.65), true)),
                        ))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .text_color(content(0.6))
                                .child(
                                    "Continue with Google or GitHub on the hosted Native Code login page. Signing in identifies you to the self-hosted identity provider and lets you connect your machines through the relay.",
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .child(account_feature(
                                    "login-01",
                                    "Google or GitHub through the hosted login page",
                                ))
                                .child(account_feature(
                                    "check-circle",
                                    "Connect your machines and use the Native Code relay",
                                ))
                                .child(account_feature(
                                    "shield",
                                    "Nothing about your chats, files, usage or providers is sent",
                                )),
                        );
                }
                hero = hero.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .pt(px(2.))
                        .child(sign_in),
                );
                vec![
                    self.group(
                        Some("account-signin"),
                        true,
                        titled("Your account", "Local-first. Nothing here is required."),
                        None,
                        None,
                        vec![hero.into_any_element(), self.account_local_row()],
                    ),
                    self.lead(vec![
                        note(
                            "Tokens are stored only in the encrypted Vault, never in plaintext files or logs. Your identity comes from the self-hosted identity provider.",
                        ),
                        self.account_privacy_links(),
                    ]),
                ]
            }
        }
    }
}
