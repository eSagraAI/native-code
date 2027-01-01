//! Settings → Account: optional Native Code account sign-in, profile, sign-out
//! and the local-first privacy copy. All network/Vault work lives in the core
//! service; this page only reads the shared [`CloudState`] entity and sends
//! intents to it, so onboarding and the sidebar stay in sync.
use super::super::widgets::{
    Tone, note, notice, primary_button, secondary_button, secondary_button_with_leading,
    status_badge, titled,
};
use super::super::{Section, SettingsView};
use crate::cloud_ui::{ACCOUNTS_DOCS_URL, PRIVACY_DOCS_URL, profile_avatar};
use crate::theme::*;
use gpui::{AnyElement, Context, SharedString, Window, div, prelude::*, px};
use native_code_core::cloud::CloudStatus;
use std::time::Duration;

impl SettingsView {
    fn account_cloud(&self) -> Option<gpui::Entity<crate::cloud_ui::CloudState>> {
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

    fn account_signed_in_page(
        &mut self,
        profile: &native_code_core::cloud::CloudProfile,
        account_url: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let avatar = profile_avatar(profile, 48., window, cx);
        let email = profile.email.trim();
        let details = if email.is_empty() {
            format!("Subject {}", profile.sub)
        } else {
            format!("{email} · Subject {}", profile.short_sub())
        };
        let mut controls = vec![status_badge("Signed in", status_ok(), true)];
        if !account_url.trim().is_empty() {
            controls.push(
                secondary_button_with_leading(
                    "account-manage",
                    "Manage account",
                    icon("external-link", 12.),
                    false,
                    false,
                )
                .debug_selector(|| "account-manage".into())
                .on_click(move |_, _, cx| cx.open_url(&account_url))
                .into_any_element(),
            );
        }
        let profile_row = self.row_with(
            Some("account-profile"),
            true,
            Some(avatar),
            profile.display_name(),
            Some(SharedString::from(details)),
            controls,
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
        let sign_out = secondary_button("account-signout", "Sign out", false, false)
            .debug_selector(|| "account-signout".into())
            .on_click(cx.listener(|this, _, _, cx| this.account_sign_out(cx)));
        let session_row = self.row(
            Some("account-session"),
            false,
            titled(
                "Sign out",
                "Removes the account tokens stored in the encrypted Vault on this PC. Local features keep working without an account.",
            ),
            None,
            vec![sign_out.into_any_element()],
        );
        let mut page = vec![self.group(
            Some("account-signed-in"),
            true,
            titled("Your account", "Local-first, optional."),
            None,
            None,
            vec![profile_row, relay_row, session_row],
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
                let spinner = crate::pulse::looping(
                    "account-signin-spinner",
                    Duration::from_secs(1),
                    crate::pulse::Rate::Smooth,
                    move |phase| {
                        icon("refresh-cw", 18.)
                            .text_color(content(0.75))
                            .with_transformation(gpui::Transformation::rotate(gpui::percentage(
                                phase,
                            )))
                    },
                )
                .into_any_element();
                let cancel = secondary_button("account-cancel", "Cancel", false, false)
                    .debug_selector(|| "account-cancel".into())
                    .on_click(cx.listener(|this, _, _, cx| this.account_cancel(cx)));
                let waiting = self.row_with(
                    Some("account-waiting"),
                    true,
                    Some(spinner),
                    titled(
                        "Waiting for your browser…",
                        "Finish signing in on the page that opened in your browser. This window updates on its own; close the tab when you are done.",
                    ),
                    Some("The sign-in page offers Google and GitHub through the Native Code identity provider.".into()),
                    vec![cancel.into_any_element()],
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
                let mut page = Vec::new();
                if let Some(error) = &error {
                    page.push(notice("account-error", Tone::Bad, error.clone(), None));
                }
                let label = if error.is_some() {
                    "Try again"
                } else {
                    "Sign in"
                };
                let sign_in = primary_button("account-signin", label, false)
                    .debug_selector(|| "account-signin".into())
                    .on_click(cx.listener(|this, _, _, cx| this.account_begin_sign_in(cx)));
                let rows = vec![
                    self.row(
                        Some("account-signin-row"),
                        true,
                        titled(
                            "Your account, optional",
                            "Sign in to connect your machines and use the Native Code relay. Continue with Google or GitHub on the Native Code login page. Or keep everything local — every local feature works without an account.",
                        ),
                        Some(
                            "Signing in never sends your chats, files, providers or usage."
                                .into(),
                        ),
                        vec![sign_in.into_any_element()],
                    ),
                    self.row(
                        Some("account-local-row"),
                        false,
                        titled(
                            "Local by default",
                            "No account is required to use Native Code. You can sign in or out at any time from Settings → Account; the sidebar and first-run screen offer the same choice.",
                        ),
                        None,
                        vec![],
                    ),
                ];
                page.push(self.group(
                    Some("account-signin"),
                    true,
                    titled(
                        "Native Code account",
                        "Local-first. Nothing here is required.",
                    ),
                    None,
                    None,
                    rows,
                ));
                page.push(
                    self.lead(vec![
                        note(
                            "Tokens are stored only in the encrypted Vault, never in plaintext files or logs. Your identity comes from the self-hosted identity provider.",
                        ),
                        self.account_privacy_links(),
                    ]),
                );
                page
            }
        }
    }
}
