//! Shell-side account surfaces: the footer account row shared by the sidebar
//! layouts and the compact rail button, plus the test hook to inject a cloud
//! client.
use super::*;
use crate::{cloud_ui, settings::Section};

impl Shell {
    fn open_account_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Section::Account, window, cx);
    }

    /// Expanded sidebar row: resolved avatar + name/masked email (signed in)
    /// or a quiet "Sign in" entry (signed out). Clicking always opens
    /// Settings → Account; the eye button reveals/hides the email everywhere.
    pub(super) fn account_footer_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let cloud = self.cloud.read(cx);
        let status = cloud.status().clone();
        let visible = cloud.visible();
        div()
            .mx_2()
            .mb_1()
            .child(cloud_ui::account_row(
                "sidebar-account",
                &status,
                visible.as_ref(),
                true,
                cx.listener(|this, _, window, cx| this.open_account_settings(window, cx)),
                Some(Box::new(cx.listener(|this, _, _, cx| {
                    let show = !this.cloud.read(cx).show_email();
                    this.cloud
                        .update(cx, |cloud, cx| cloud.set_show_email(show, cx));
                }))),
            ))
            .into_any_element()
    }

    /// Compact rail button (icon rail / collapsed project rail).
    pub(super) fn account_compact_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cloud = self.cloud.read(cx);
        let status = cloud.status().clone();
        let visible = cloud.visible();
        let label = cloud_ui::sidebar_account_label(&status, visible.as_ref());
        cloud_ui::account_row(
            id,
            &status,
            visible.as_ref(),
            false,
            cx.listener(|this, _, window, cx| this.open_account_settings(window, cx)),
            None,
        )
        .tooltip(move |_, cx| {
            cx.new(|_| crate::shell::icon_rail::RailTooltip(label.clone()))
                .into()
        })
        .into_any_element()
    }

    /// Replaces the shared account client (tests only). Onboarding created
    /// afterwards and the Settings context pick up the same entity.
    #[cfg(test)]
    pub(crate) fn set_cloud_client(
        &mut self,
        client: std::sync::Arc<dyn crate::cloud_ui::CloudClient>,
        cx: &mut Context<Self>,
    ) {
        self.cloud = cx.new(|cx| crate::cloud_ui::CloudState::new(client, cx));
        if self.settings.is_some() {
            self.sync_settings(cx);
        }
        cx.notify();
    }

    /// Points the shared account state at a profile folder (tests only).
    #[cfg(test)]
    pub(crate) fn set_profile_root(&mut self, root: std::path::PathBuf, cx: &mut Context<Self>) {
        self.cloud
            .update(cx, |cloud, cx| cloud.set_profile_root(Some(root), cx));
        if self.settings.is_some() {
            self.sync_settings(cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud_ui::FakeCloud;
    use crate::onboarding::STORE_KEY;
    use gpui::{
        Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions,
        point, size,
    };
    use native_code_core::cloud::{CloudProfile, CloudStatus};
    use native_code_core::store::Store;
    use std::sync::{Arc, Mutex};

    fn memory_store() -> Database {
        Arc::new(Mutex::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
        ))
    }

    fn fixture_profile() -> CloudProfile {
        CloudProfile {
            sub: "fixture-sub-0001".into(),
            email: "ada@example.test".into(),
            name: "Ada Lovelace".into(),
            picture: None,
        }
    }

    fn shell_window(cx: &mut TestAppContext, fake: Arc<FakeCloud>) -> WindowHandle<Shell> {
        cx.update(|cx| cx.set_reduce_motion(true));
        let store = memory_store();
        let window = cx
            .update(|cx| {
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.), px(0.)),
                            size(px(1200.), px(1500.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| {
                        cx.new(|cx| {
                            Shell::new(store.clone(), Vec::new(), "/work/fresh".into(), None, cx)
                        })
                    },
                )
            })
            .unwrap();
        window
            .update(cx, |shell, _, cx| shell.set_cloud_client(fake, cx))
            .unwrap();
        cx.run_until_parked();
        window
    }

    fn visual_for(window: WindowHandle<Shell>, cx: &mut TestAppContext) -> VisualTestContext {
        cx.refresh().unwrap();
        VisualTestContext::from_window(window.into(), cx)
    }

    fn click(visual: &mut VisualTestContext, selector: &'static str) {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be rendered"));
        visual.simulate_click(bounds.center(), Default::default());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn onboarding_account_moves_from_signed_out_to_signing_in_to_signed_in(
        cx: &mut TestAppContext,
    ) {
        let fake = Arc::new(FakeCloud::new());
        let window = shell_window(cx, fake.clone());
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        assert!(visual.debug_bounds("onboarding-account").is_some());
        assert!(visual.debug_bounds("onboarding-account-signin").is_some());
        assert!(visual.debug_bounds("onboarding-account-local").is_some());
        assert!(
            visual.debug_bounds("onboarding-provider-codex").is_none(),
            "the account choice comes before Provider & model"
        );

        click(visual, "onboarding-account-signin");
        assert_eq!(fake.begins(), 1);
        assert!(
            visual.debug_bounds("onboarding-account-cancel").is_some(),
            "SigningIn shows the waiting state"
        );
        assert!(
            visual.debug_bounds("onboarding-account-spinner").is_some(),
            "SigningIn shows the subtle spinner"
        );
        assert!(visual.debug_bounds("onboarding-account-signin").is_none());
        assert!(visual.debug_bounds("onboarding-account-local").is_some());

        fake.complete_signed_in(fixture_profile());
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-account-profile").is_some());
        assert!(visual.debug_bounds("onboarding-account-continue").is_some());
        assert!(visual.debug_bounds("onboarding-account-manage").is_some());
        assert!(visual.debug_bounds("onboarding-account-signout").is_some());
        assert!(visual.debug_bounds("onboarding-account-cancel").is_none());
        assert!(visual.debug_bounds("onboarding-account-spinner").is_none());
        window
            .update(visual, |shell, _, cx| match shell.cloud.read(cx).status() {
                CloudStatus::SignedIn(profile, _) => {
                    assert_eq!(profile.email, "ada@example.test");
                    // The signed-in onboarding card shows the masked email by
                    // default; the full address is never the visible text.
                    let visible =
                        crate::cloud_ui::VisibleProfile::resolve(profile, shell.cloud.read(cx));
                    assert_eq!(visible.email_text(), "a•••@e•••.test");
                }
                other => panic!("expected signed in, got {other:?}"),
            })
            .unwrap();

        click(visual, "onboarding-account-continue");
        assert!(
            visual.debug_bounds("onboarding-provider-codex").is_some(),
            "Continue after sign-in advances to Provider & model"
        );
        assert!(visual.debug_bounds("onboarding-account").is_none());
    }

    #[gpui::test]
    fn onboarding_account_error_offers_retry_and_continue_in_local(cx: &mut TestAppContext) {
        let fake = Arc::new(FakeCloud::new());
        let window = shell_window(cx, fake.clone());
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        click(visual, "onboarding-account-signin");
        fake.complete_error("Sign-in was denied. You can try again or continue in local.");
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-account-error").is_some());
        assert!(visual.debug_bounds("onboarding-account-retry").is_some());
        assert!(visual.debug_bounds("onboarding-account-local").is_some());
        assert!(visual.debug_bounds("onboarding-account-cancel").is_none());

        click(visual, "onboarding-account-retry");
        assert_eq!(fake.begins(), 2, "Retry starts the flow again");
        assert_eq!(fake.cancels(), 0);
        assert!(visual.debug_bounds("onboarding-account-cancel").is_some());
        assert!(visual.debug_bounds("onboarding-account-error").is_none());

        fake.complete_error("Still unavailable.");
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-account-error").is_some());

        click(visual, "onboarding-account-local");
        assert!(
            visual.debug_bounds("onboarding-provider-codex").is_some(),
            "Continue in local never blocks on the account"
        );
        assert!(visual.debug_bounds("onboarding-account-error").is_none());
    }

    #[gpui::test]
    fn onboarding_account_cancel_and_sign_out_return_to_signed_out(cx: &mut TestAppContext) {
        let fake = Arc::new(FakeCloud::new());
        let window = shell_window(cx, fake.clone());
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        click(visual, "onboarding-account-signin");
        assert!(visual.debug_bounds("onboarding-account-spinner").is_some());
        click(visual, "onboarding-account-cancel");
        assert_eq!(fake.cancels(), 1);
        assert!(visual.debug_bounds("onboarding-account-signin").is_some());
        assert!(visual.debug_bounds("onboarding-account-local").is_some());
        assert!(visual.debug_bounds("onboarding-account-spinner").is_none());

        fake.complete_signed_in(fixture_profile());
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-account-profile").is_some());
        assert!(visual.debug_bounds("onboarding-account-manage").is_some());
        click(visual, "onboarding-account-signout");
        assert_eq!(fake.sign_outs(), 1);
        assert!(visual.debug_bounds("onboarding-account-profile").is_none());
        assert!(visual.debug_bounds("onboarding-account-manage").is_none());
        assert!(visual.debug_bounds("onboarding-account-signin").is_some());
        assert!(
            visual.debug_bounds("onboarding-account-local").is_some(),
            "signing out keeps Continue in local available"
        );
    }

    #[gpui::test]
    fn onboarding_continue_in_local_skips_account_and_persists_completion(cx: &mut TestAppContext) {
        let fake = Arc::new(FakeCloud::new());
        let store = memory_store();

        let window = cx
            .update(|cx| {
                cx.set_reduce_motion(true);
                cx.open_window(Default::default(), |_, cx| {
                    cx.new(|cx| {
                        Shell::new(store.clone(), Vec::new(), "/work/fresh".into(), None, cx)
                    })
                })
            })
            .unwrap();
        window
            .update(cx, |shell, _, cx| shell.set_cloud_client(fake.clone(), cx))
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        click(visual, "onboarding-account-local");
        assert!(visual.debug_bounds("onboarding-provider-codex").is_some());
        assert_eq!(fake.begins(), 0, "Continue in local never starts sign-in");
        assert_eq!(fake.sign_outs(), 0);
        assert!(
            locked(&store)
                .unwrap()
                .setting(STORE_KEY)
                .unwrap()
                .is_none(),
            "the rest of setup is still offered after continuing in local"
        );

        click(visual, "onboarding-skip");
        window
            .update(visual, |shell, _, _| {
                assert!(shell.onboarding.is_none());
                assert!(
                    locked(&shell.store)
                        .unwrap()
                        .setting(STORE_KEY)
                        .unwrap()
                        .is_some(),
                    "finishing onboarding persists completion"
                );
            })
            .unwrap();

        // Existing users who already completed onboarding-v1 are not asked again.
        let second = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    cx.new(|cx| {
                        Shell::new(store.clone(), Vec::new(), "/work/fresh".into(), None, cx)
                    })
                })
            })
            .unwrap();
        second
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        second
            .update(cx, |shell, _, _| assert!(shell.onboarding.is_none()))
            .unwrap();
    }

    #[gpui::test]
    fn settings_account_page_covers_signed_out_progress_error_profile_and_sign_out(
        cx: &mut TestAppContext,
    ) {
        let fake = Arc::new(FakeCloud::new());
        let window = shell_window(cx, fake.clone());
        window
            .update(cx, |shell, window, cx| {
                shell.open_settings(Section::Account, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        window
            .update(visual, |shell, _, cx| {
                assert_eq!(
                    shell.settings.as_ref().unwrap().read(cx).section,
                    Section::Account
                )
            })
            .unwrap();
        assert!(visual.debug_bounds("account-signin").is_some());
        assert!(visual.debug_bounds("account-privacy-link").is_some());
        assert!(visual.debug_bounds("account-docs-link").is_some());
        assert!(visual.debug_bounds("account-signout").is_none());

        click(visual, "account-signin");
        assert_eq!(fake.begins(), 1);
        assert!(visual.debug_bounds("account-cancel").is_some());
        assert!(visual.debug_bounds("account-signin-spinner").is_some());
        assert!(
            visual
                .debug_bounds("settings-row-account-waiting")
                .is_some()
        );
        assert!(visual.debug_bounds("account-signin").is_none());

        fake.complete_error("Sign-in was denied. You can try again or continue in local.");
        visual.run_until_parked();
        assert!(visual.debug_bounds("account-error").is_some());
        assert!(visual.debug_bounds("account-signin").is_some());
        assert!(visual.debug_bounds("account-cancel").is_none());
        assert!(visual.debug_bounds("account-signin-spinner").is_none());

        click(visual, "account-signin");
        assert_eq!(fake.begins(), 2, "Try again restarts the sign-in flow");
        fake.complete_signed_in(fixture_profile());
        visual.run_until_parked();
        assert!(
            visual
                .debug_bounds("settings-row-account-profile")
                .is_some()
        );
        assert!(visual.debug_bounds("account-signout").is_some());
        assert!(visual.debug_bounds("account-manage").is_some());
        assert!(visual.debug_bounds("account-error").is_none());
        assert!(visual.debug_bounds("account-signin").is_none());

        click(visual, "account-signout");
        assert_eq!(fake.sign_outs(), 1);
        assert!(visual.debug_bounds("account-signout").is_none());
        assert!(
            visual
                .debug_bounds("settings-row-account-profile")
                .is_none()
        );
        assert!(visual.debug_bounds("account-signin").is_some());
        assert!(visual.debug_bounds("account-privacy-link").is_some());
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(*shell.cloud.read(cx).status(), CloudStatus::SignedOut)
            })
            .unwrap();
    }

    #[gpui::test]
    fn settings_account_cancel_returns_to_signed_out(cx: &mut TestAppContext) {
        let fake = Arc::new(FakeCloud::new());
        let window = shell_window(cx, fake.clone());
        window
            .update(cx, |shell, window, cx| {
                shell.open_settings(Section::Account, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();
        click(visual, "account-signin");
        assert!(visual.debug_bounds("account-cancel").is_some());
        click(visual, "account-cancel");
        assert_eq!(fake.cancels(), 1);
        assert!(visual.debug_bounds("account-signin").is_some());
        assert!(visual.debug_bounds("account-cancel").is_none());
        assert!(visual.debug_bounds("account-error").is_none());
    }

    #[gpui::test]
    fn sidebar_account_entry_opens_settings_account_and_stays_in_sync(cx: &mut TestAppContext) {
        let fake = Arc::new(FakeCloud::new());
        fake.complete_signed_in(fixture_profile());
        let window = shell_window(cx, fake.clone());
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        // The focused layout's icon rail carries the compact account button.
        assert!(visual.debug_bounds("icon-rail-account").is_some());
        click(visual, "icon-rail-account");
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert_eq!(
                    shell.settings.as_ref().unwrap().read(cx).section,
                    Section::Account
                );
                assert!(fake.reloads() >= 1, "opening Account reloads the Vault");
                match shell.cloud.read(cx).status() {
                    CloudStatus::SignedIn(profile, _) => {
                        assert_eq!(profile.name, "Ada Lovelace")
                    }
                    other => panic!("expected signed in, got {other:?}"),
                }
            })
            .unwrap();
        assert!(
            visual
                .debug_bounds("settings-row-account-profile")
                .is_some()
        );

        // Sign-out from Settings clears the same shared state used by the rail.
        click(visual, "account-signout");
        assert!(visual.debug_bounds("account-signin").is_some());
        assert!(visual.debug_bounds("icon-rail-account").is_some());
    }

    /// A real PNG fixture in a unique temp folder for avatar tests.
    fn png_avatar(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 40, 20, 255]));
        image.save(&path).unwrap();
        path
    }

    fn temp_profile_root(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "native-code-account-{label}-{}-{}",
            std::process::id(),
            native_code_core::time::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Signed-in shell with the shared cloud state pointed at `root`.
    fn signed_in_shell_with_profile(
        cx: &mut TestAppContext,
        root: std::path::PathBuf,
    ) -> (WindowHandle<Shell>, Arc<FakeCloud>) {
        let fake = Arc::new(FakeCloud::new());
        fake.complete_signed_in(fixture_profile());
        let window = shell_window(cx, fake.clone());
        window
            .update(cx, |shell, _, cx| shell.set_profile_root(root, cx))
            .unwrap();
        (window, fake)
    }

    #[gpui::test]
    fn account_email_is_masked_by_default_and_toggles_from_sidebar_and_settings(
        cx: &mut TestAppContext,
    ) {
        let root = temp_profile_root("email");
        let (window, _fake) = signed_in_shell_with_profile(cx, root.clone());
        window
            .update(cx, |shell, window, cx| {
                shell.open_settings(Section::Account, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        let masked = "a•••@e•••.test";
        window
            .update(visual, |shell, _, cx| {
                let cloud = shell.cloud.read(cx);
                let visible = cloud.visible().expect("signed in");
                assert_eq!(visible.email_text(), masked);
                assert_eq!(visible.masked_email, masked);
                assert_eq!(
                    cloud_ui::sidebar_account_label(cloud.status(), Some(&visible)),
                    format!("Native Code account: Ada Lovelace ({masked})"),
                    "accessible label never carries the full email while hidden"
                );
            })
            .unwrap();
        assert!(visual.debug_bounds("account-email-toggle").is_some());
        assert!(
            visual
                .debug_bounds("settings-row-account-profile")
                .is_some()
        );

        // Reveal from Settings: the sidebar resolves the same unmasked email.
        click(visual, "account-email-toggle");
        window
            .update(visual, |shell, _, cx| {
                let cloud = shell.cloud.read(cx);
                let visible = cloud.visible().unwrap();
                assert!(visible.show_email);
                assert_eq!(visible.email_text(), "ada@example.test");
                assert_eq!(
                    cloud_ui::sidebar_account_label(cloud.status(), Some(&visible)),
                    "Native Code account: Ada Lovelace (ada@example.test)"
                );
            })
            .unwrap();
        // Persisted for the next launch.
        assert!(
            native_code_core::cloud::LocalProfileStore::new(root.clone())
                .load()
                .show_email
        );

        // Hide again from the sidebar row's eye button.
        window
            .update(visual, |shell, _, cx| {
                // The sidebar row lives behind the Settings overlay; toggle
                // through the same handler the sidebar button calls.
                let show = !shell.cloud.read(cx).show_email();
                shell
                    .cloud
                    .update(cx, |cloud, cx| cloud.set_show_email(show, cx));
                assert!(!shell.cloud.read(cx).show_email());
                assert_eq!(shell.cloud.read(cx).visible().unwrap().email_text(), masked);
            })
            .unwrap();
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                assert!(!shell.cloud.read(cx).show_email());
            })
            .unwrap();
    }

    #[gpui::test]
    fn sidebar_eye_button_toggles_email_and_does_not_open_settings(cx: &mut TestAppContext) {
        let root = temp_profile_root("sidebar-eye");
        let (window, _fake) = signed_in_shell_with_profile(cx, root);
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        assert!(
            visual.debug_bounds("sidebar-account").is_some(),
            "the expanded sidebar account row is rendered"
        );
        assert!(
            visual
                .debug_bounds("sidebar-account-email-toggle")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("sidebar-account-email-toggle")
                .unwrap()
                .size
                .width
                > px(0.)
        );
        click(visual, "sidebar-account-email-toggle");
        window
            .update(visual, |shell, _, cx| {
                assert!(shell.cloud.read(cx).show_email(), "eye reveals the email");
                assert!(
                    shell.settings.is_none(),
                    "revealing the email never opens Settings"
                );
            })
            .unwrap();
        assert_eq!(
            window
                .read_with(visual, |shell, cx| {
                    shell.cloud.read(cx).visible().unwrap().email_text()
                })
                .unwrap(),
            "ada@example.test"
        );
        click(visual, "sidebar-account-email-toggle");
        window
            .update(visual, |shell, _, cx| {
                assert!(!shell.cloud.read(cx).show_email(), "eye hides it again");
                assert_eq!(
                    shell.cloud.read(cx).visible().unwrap().email_text(),
                    "a•••@e•••.test"
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn settings_edit_profile_saves_name_and_avatar_and_propagates_to_sidebar(
        cx: &mut TestAppContext,
    ) {
        let root = temp_profile_root("edit");
        let (window, _fake) = signed_in_shell_with_profile(cx, root.clone());
        window
            .update(cx, |shell, window, cx| {
                shell.open_settings(Section::Account, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        // IdP name shows until an override is saved.
        assert!(visual.debug_bounds("account-edit-profile").is_some());
        click(visual, "account-edit-profile");
        assert!(visual.debug_bounds("account-name-field").is_some());
        assert!(visual.debug_bounds("account-change-photo").is_some());
        assert!(visual.debug_bounds("account-edit-save").is_some());
        assert!(visual.debug_bounds("account-edit-cancel").is_some());

        window
            .update(visual, |shell, _, cx| {
                let settings = shell.settings.as_ref().unwrap().read(cx);
                let input = settings
                    .account
                    .name_input
                    .clone()
                    .expect("name field created on edit");
                input.update(cx, |input, cx| {
                    input.set_text("  Countess Ada  ".into(), cx)
                });
            })
            .unwrap();
        visual.run_until_parked();
        click(visual, "account-edit-save");
        window
            .update(visual, |shell, _, cx| {
                let cloud = shell.cloud.read(cx);
                let visible = cloud.visible().unwrap();
                assert_eq!(visible.name, "Countess Ada", "trimmed local override");
                assert_eq!(visible.initials, "CA");
                // The IdP profile stays untouched.
                match cloud.status() {
                    CloudStatus::SignedIn(profile, _) => {
                        assert_eq!(profile.name, "Ada Lovelace");
                        assert_eq!(profile.email, "ada@example.test");
                    }
                    other => panic!("expected signed in, got {other:?}"),
                }
                let settings = shell.settings.as_ref().unwrap().read(cx);
                assert!(!settings.account.editing, "Save closes the editor");
                assert!(
                    settings
                        .account
                        .feedback
                        .as_ref()
                        .is_some_and(|(message, error)| !*error && message.contains("updated")),
                    "Save leaves non-error feedback"
                );
            })
            .unwrap();
        // The sidebar row resolves the same local name.
        window
            .update(visual, |shell, _, cx| {
                let cloud = shell.cloud.read(cx);
                assert_eq!(
                    cloud_ui::sidebar_account_label(cloud.status(), cloud.visible().as_ref()),
                    "Native Code account: Countess Ada (a•••@e•••.test)"
                );
            })
            .unwrap();
        assert_eq!(
            native_code_core::cloud::LocalProfileStore::new(root.clone())
                .load()
                .display_name
                .as_deref(),
            Some("Countess Ada")
        );

        // Change photo through the native dialog (simulated with a temp PNG).
        let source = png_avatar(&root, "source.png");
        click(visual, "account-edit-profile");
        click(visual, "account-change-photo");
        assert!(
            visual.did_prompt_for_paths(),
            "Change photo opens the native dialog"
        );
        let chosen = source.clone();
        visual.simulate_path_prompt_response(move |options| {
            assert!(options.files && !options.directories && !options.multiple);
            Some(vec![chosen.clone()])
        });
        visual.run_until_parked();
        window
            .update(visual, |shell, _, cx| {
                let settings = shell.settings.as_ref().unwrap().read(cx);
                assert_eq!(
                    settings.account.draft_avatar.as_deref(),
                    Some(source.as_path()),
                    "the chosen file is staged, not installed until Save"
                );
                assert!(
                    native_code_core::cloud::LocalProfileStore::new(root.clone())
                        .load()
                        .avatar_path
                        .is_none(),
                    "Cancel would leave the store untouched"
                );
            })
            .unwrap();
        click(visual, "account-edit-save");
        let avatar_path = window
            .update(visual, |shell, _, cx| {
                let cloud = shell.cloud.read(cx);
                let visible = cloud.visible().unwrap();
                assert!(visible.local_avatar);
                let path = cloud.profile().avatar_path.clone().expect("avatar saved");
                assert!(path.starts_with(root.join("avatars")));
                assert!(path.is_file());
                assert_eq!(
                    std::fs::read(&path).unwrap(),
                    std::fs::read(&source).unwrap()
                );
                assert!(
                    visible
                        .picture
                        .unwrap()
                        .ends_with(path.file_name().unwrap().to_str().unwrap())
                );
                path
            })
            .unwrap();

        // Remove photo: back to IdP picture (none here) or initials.
        click(visual, "account-edit-profile");
        click(visual, "account-remove-photo");
        click(visual, "account-edit-save");
        window
            .update(visual, |shell, _, cx| {
                let cloud = shell.cloud.read(cx);
                let visible = cloud.visible().unwrap();
                assert!(cloud.profile().avatar_path.is_none());
                assert!(!visible.local_avatar);
                assert_eq!(visible.picture, None, "no IdP picture → initials");
                assert_eq!(visible.initials, "CA");
                assert!(!avatar_path.exists(), "removed copy is deleted");
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[gpui::test]
    fn settings_edit_profile_cancel_discards_and_invalid_name_shows_error(cx: &mut TestAppContext) {
        let root = temp_profile_root("cancel");
        let (window, _fake) = signed_in_shell_with_profile(cx, root.clone());
        window
            .update(cx, |shell, window, cx| {
                shell.open_settings(Section::Account, window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        let mut visual_state = visual_for(window, cx);
        let visual = &mut visual_state;
        visual.run_until_parked();

        click(visual, "account-edit-profile");
        window
            .update(visual, |shell, _, cx| {
                let input = shell
                    .settings
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .account
                    .name_input
                    .clone()
                    .expect("name field exists while editing");
                input.update(cx, |input, cx| input.set_text("x".repeat(61), cx));
            })
            .unwrap();
        visual.run_until_parked();
        click(visual, "account-edit-save");
        assert!(
            visual.debug_bounds("account-edit-error").is_some(),
            "a 61-character name is rejected inline"
        );
        window
            .update(visual, |shell, _, cx| {
                let settings = shell.settings.as_ref().unwrap().read(cx);
                assert!(
                    settings.account.editing,
                    "invalid save keeps the editor open"
                );
                assert_eq!(shell.cloud.read(cx).visible().unwrap().name, "Ada Lovelace");
            })
            .unwrap();

        // Cancel discards the draft.
        click(visual, "account-edit-cancel");
        window
            .update(visual, |shell, _, cx| {
                let settings = shell.settings.as_ref().unwrap().read(cx);
                assert!(!settings.account.editing);
                assert!(settings.account.draft_name.is_empty());
                assert_eq!(shell.cloud.read(cx).visible().unwrap().name, "Ada Lovelace");
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }
}
