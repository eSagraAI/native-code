//! Settings → Account: optional Native Code account sign-in, profile, sign-out
//! and the local-first privacy copy. All network/Vault work lives in the core
//! service; this page only reads the shared [`CloudState`] entity and sends
//! intents to it, so onboarding and the sidebar stay in sync.
use super::super::widgets::{note, secondary_button, status_badge, titled};
use super::super::{Section, SettingsView};
use crate::cloud_ui::{
    ACCOUNTS_DOCS_URL, CloudState, PRIVACY_DOCS_URL, account_button, account_emblem,
    account_feature, account_header, error_emblem, inline_error, profile_avatar_ringed,
    signing_tile,
};
use crate::theme::*;
use gpui::{AnyElement, Context, Window, div, prelude::*, px};
use native_code_core::cloud::CloudStatus;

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

    /// Re-reads the Vault when Settings → Account opens (e.g. after unlocking
    /// the Vault) and lets a near-expiry session refresh off the UI thread.
    pub(in crate::settings) fn watch_account(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Account {
            return;
        }
        if let Some(cloud) = self.account_cloud()
            && !matches!(cloud.read(cx).status(), CloudStatus::SigningIn)
        {
            cloud.update(cx, |cloud, cx| cloud.reload(cx));
        }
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

    fn account_signed_in_page(
        &mut self,
        profile: &native_code_core::cloud::CloudProfile,
        account_url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let avatar = profile_avatar_ringed(profile, 48., window, cx);
        let email = profile.email.trim();
        let subtitle = if email.is_empty() {
            format!("Subject {}", profile.sub)
        } else {
            email.to_owned()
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
        let mut header = card_wash()
            .debug_selector(|| "settings-row-account-profile".into())
            .gap(px(10.))
            .pb(px(14.))
            .child(account_header(
                avatar,
                profile.display_name(),
                subtitle,
                Some(status_badge("Signed in", status_ok(), true)),
            ));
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
            vec![profile_block.into_any_element(), relay_row, session_row],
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
