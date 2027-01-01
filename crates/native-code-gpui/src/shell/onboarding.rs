//! Shell integration for the one-time onboarding modal: first-run detection,
//! persisted completion, preference updates and destination actions.
use super::*;
use crate::{
    onboarding::{Event, Onboarding, STORE_KEY},
    settings::{Preferences, Section},
};

pub(super) struct Open {
    view: Entity<Onboarding>,
    restore: Option<FocusHandle>,
    _events: Subscription,
}

impl Shell {
    /// Shows onboarding on a clean first launch. Existing usage or a marked
    /// store setting suppresses it (and marks the setting for future runs).
    pub(crate) fn onboarding_if_first_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.onboarding.is_some() {
            return;
        }
        let marked = locked(&self.store)
            .ok()
            .and_then(|store| store.setting(STORE_KEY).ok().flatten())
            .is_some();
        if marked {
            return;
        }
        let has_usage = self.had_saved_state
            || self.workspace.preferences != Preferences::default()
            || self
                .session_summaries
                .values()
                .any(|session| session.has_messages)
            || self
                .bots
                .as_ref()
                .is_some_and(|bots| !bots.read(cx).roster.bots.is_empty());
        if has_usage {
            let _ = locked(&self.store).and_then(|store| store.save_setting(STORE_KEY, "1"));
            return;
        }
        let data_dir = locked(&self.store)
            .ok()
            .and_then(|store| store.data_dir().map(std::path::Path::to_path_buf));
        let view = cx.new(|cx| {
            Onboarding::new(
                self.workspace.preferences.clone(),
                self.workspace.project.clone(),
                data_dir,
                Some(self.cloud.clone()),
                cx,
            )
        });
        let events = cx.subscribe_in(&view, window, |this, _, event: &Event, window, cx| {
            this.onboarding_event(event, window, cx);
        });
        let restore = window.focused(cx);
        self.onboarding = Some(Open {
            view,
            restore,
            _events: events,
        });
        cx.notify();
    }

    pub(super) fn finish_onboarding(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        restore_focus: bool,
    ) {
        let Some(open) = self.onboarding.take() else {
            return;
        };
        let _ = locked(&self.store).and_then(|store| store.save_setting(STORE_KEY, "1"));
        if restore_focus {
            if let Some(restore) = open.restore {
                window.focus(&restore, cx);
            } else {
                self.focus_active(window, cx);
            }
        }
        cx.notify();
    }

    fn onboarding_event(&mut self, event: &Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Dismiss => self.finish_onboarding(window, cx, true),
            Event::OpenProviders => {
                self.finish_onboarding(window, cx, true);
                self.open_settings(Section::Providers, window, cx);
            }
            Event::OpenMarketplace => {
                self.finish_onboarding(window, cx, true);
                self.open_marketplace(window, cx);
            }
            Event::NewThread => {
                self.finish_onboarding(window, cx, true);
                self.request_new_thread(new_thread::NewThreadContext::Default, window, cx);
            }
            Event::NewBot => {
                self.finish_onboarding(window, cx, true);
                if let Some(bots) = self.bots.clone() {
                    bots.update(cx, |bots, cx| bots.create(window, cx));
                }
            }
            Event::DescribeBot => {
                self.finish_onboarding(window, cx, true);
                if let Some(bots) = self.bots.clone() {
                    bots.update(cx, |bots, cx| {
                        bots.open_creator(crate::bots::CreatorTab::Describe, window, cx)
                    });
                }
            }
            Event::TeamPacks => {
                self.finish_onboarding(window, cx, true);
                if let Some(bots) = self.bots.clone() {
                    bots.update(cx, |bots, cx| {
                        bots.open_creator(crate::bots::CreatorTab::Packs, window, cx)
                    });
                }
            }
            Event::ProviderChanged(id) => {
                if Kind::parse(id).is_some() || native_code_core::engines::is_custom_harness(id) {
                    self.workspace.preferences.default_provider = Some(id.clone());
                    self.apply_preferences(cx);
                    self.persist(cx);
                    cx.notify();
                }
            }
            Event::ModelChanged(provider, model) => {
                if Kind::parse(provider).is_some()
                    || native_code_core::engines::is_custom_harness(provider)
                {
                    self.workspace
                        .preferences
                        .default_models
                        .insert(provider.clone(), model.clone());
                    self.apply_preferences(cx);
                    self.persist(cx);
                    cx.notify();
                }
            }
            Event::ProviderInstalled(kind) => {
                native_code_core::catalog::invalidate_all(*kind);
                self.sync_settings(cx);
                cx.notify();
            }
            Event::MalibuDisconnected => {
                let malibu_default = self
                    .workspace
                    .preferences
                    .default_models
                    .get("pi")
                    .is_some_and(|model| model.starts_with("malibu/"));
                if malibu_default {
                    self.workspace.preferences.default_models.remove("pi");
                }
                if malibu_default
                    && self.workspace.preferences.default_provider.as_deref() == Some("pi")
                {
                    self.workspace.preferences.default_provider = None;
                }
                self.apply_preferences(cx);
                self.persist(cx);
                cx.notify();
            }
        }
    }

    pub(super) fn onboarding_modal(
        &self,
        _window: &Window,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.onboarding.as_ref()?;
        Some(open.view.clone().into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use native_code_core::store::Store;
    use std::sync::{Arc, Mutex};

    fn memory_store() -> Database {
        Arc::new(Mutex::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
        ))
    }

    /// The account step is first; continue in local to reach Provider & model.
    fn continue_in_local(visual: &mut VisualTestContext) {
        assert!(
            visual.debug_bounds("onboarding-account").is_some(),
            "the account step is shown first"
        );
        let local = visual
            .debug_bounds("onboarding-account-local")
            .expect("account step offers Continue in local");
        visual.simulate_click(local.center(), Default::default());
        visual.run_until_parked();
    }

    #[gpui::test]
    fn first_run_walks_steps_persists_and_returns_focus(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let store = memory_store();
        let blank = locked(&store)
            .unwrap()
            .create("codex", "/work/fresh")
            .unwrap();
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    let store = store.clone();
                    let blank = blank.clone();
                    cx.new(|cx| Shell::new(store, vec![blank], "/work/fresh".into(), None, cx))
                })
            })
            .unwrap();
        let composer = window
            .update(cx, |shell, window, cx| {
                shell.open(blank.id, window, cx);
                let input = shell.sessions[&blank.id].read(cx).input.clone();
                window.focus(&input.focus_handle(cx), cx);
                input
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-modal").is_some());
        assert!(visual.debug_bounds("onboarding-card").is_some());
        continue_in_local(visual);
        assert!(visual.debug_bounds("onboarding-provider-codex").is_some());

        // Provider cards lay out three per flex row with equal widths.
        let claude = visual.debug_bounds("onboarding-provider-claude").unwrap();
        let codex = visual.debug_bounds("onboarding-provider-codex").unwrap();
        let cursor = visual.debug_bounds("onboarding-provider-cursor").unwrap();
        assert_eq!(claude.top(), codex.top());
        assert_eq!(codex.top(), cursor.top());
        assert!(codex.left() > claude.left());
        assert!(cursor.left() > codex.left());
        assert!(
            (claude.size.width - codex.size.width).abs() <= px(1.),
            "claude {} codex {} cursor {}",
            claude.size.width,
            codex.size.width,
            cursor.size.width
        );
        assert!(
            (codex.size.width - cursor.size.width).abs() <= px(1.),
            "claude {} codex {} cursor {}",
            claude.size.width,
            codex.size.width,
            cursor.size.width
        );
        visual.simulate_click(claude.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, window, cx| {
                assert_eq!(
                    shell.workspace.preferences.default_provider.as_deref(),
                    Some("claude")
                );
                let view = &shell.onboarding.as_ref().unwrap().view;
                assert!(
                    view.read(cx).focus_handle(cx).contains_focused(window, cx),
                    "the modal owns focus while open"
                );
                assert!(
                    !shell.sessions[&blank.id]
                        .read(cx)
                        .input
                        .focus_handle(cx)
                        .is_focused(window),
                    "the modal owns focus while open"
                );
            })
            .unwrap();
        window
            .update(visual, |shell, _, cx| {
                let view = &shell.onboarding.as_ref().unwrap().view;
                view.update(cx, |view, cx| {
                    view.seed_runtime_for_test(
                        Kind::Claude,
                        native_code_core::provider::ProviderRuntimeStatus {
                            resolved: native_code_core::provider::ResolvedRuntime {
                                path: None,
                                source: native_code_core::provider::RuntimeSource::Missing,
                            },
                            managed: None,
                            locked: Some(native_code_core::runtimes::Entry {
                                version: "2.1.357".into(),
                                url: "https://example.invalid/claude.zip".into(),
                                sha256: "a".repeat(64),
                                size: 1024,
                                archive: native_code_core::runtimes::ArchiveFormat::Zip,
                                entry: Some("claude.exe".into()),
                                update_url: None,
                            }),
                            update_available: false,
                        },
                        None,
                    );
                    cx.notify();
                });
            })
            .unwrap();
        visual.run_until_parked();
        assert!(
            visual
                .debug_bounds("onboarding-runtime-action-claude")
                .is_some(),
            "not-installed managed providers offer Install in onboarding"
        );
        assert!(
            visual.debug_bounds("onboarding-runtime-check").is_some(),
            "onboarding exposes Check for updates"
        );

        let next = visual.debug_bounds("onboarding-next").unwrap();
        visual.simulate_click(next.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-open-marketplace").is_some());
        let next = visual.debug_bounds("onboarding-next").unwrap();
        visual.simulate_click(next.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-new-thread").is_some());
        assert!(visual.debug_bounds("onboarding-new-bot").is_some());
        assert!(visual.debug_bounds("onboarding-describe-bot").is_some());
        assert!(visual.debug_bounds("onboarding-team-packs").is_some());

        let skip = visual.debug_bounds("onboarding-skip").unwrap();
        visual.simulate_click(skip.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, window, cx| {
                assert!(shell.onboarding.is_none());
                assert!(
                    locked(&shell.store)
                        .unwrap()
                        .setting(STORE_KEY)
                        .unwrap()
                        .is_some(),
                    "skipping persists completion"
                );
                assert!(
                    composer.focus_handle(cx).is_focused(window),
                    "closing returns focus to the composer"
                );
            })
            .unwrap();

        let second = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    let store = store.clone();
                    let blank = blank.clone();
                    cx.new(|cx| Shell::new(store, vec![blank], "/work/fresh".into(), None, cx))
                })
            })
            .unwrap();
        second
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
        second
            .update(cx, |shell, _, _| assert!(shell.onboarding.is_none()))
            .unwrap();
    }

    #[gpui::test]
    fn onboarding_is_suppressed_by_prior_usage(cx: &mut TestAppContext) {
        let used = memory_store();
        {
            let mut db = locked(&used).unwrap();
            let session = db.create("codex", "/work/used").unwrap();
            db.write_rows(
                session.id,
                0,
                &[native_code_core::transcript::Row {
                    role: "user".into(),
                    text: "Already using Native Code".into(),
                    first: true,
                    sent_at: None,
                }],
            )
            .unwrap();
        }
        let summaries = locked(&used).unwrap().sessions().unwrap();
        assert!(summaries.iter().any(|summary| summary.has_messages));
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    let store = used.clone();
                    cx.new(|cx| Shell::new(store, summaries.clone(), "/work/used".into(), None, cx))
                })
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                let id = summaries[0].id;
                shell.open(id, window, cx);
                shell.onboarding_if_first_run(window, cx);
                assert!(shell.onboarding.is_none());
                assert!(
                    locked(&shell.store)
                        .unwrap()
                        .setting(STORE_KEY)
                        .unwrap()
                        .is_some(),
                    "existing usage is remembered so later launches skip the check"
                );
            })
            .unwrap();
        cx.run_until_parked();
    }

    #[gpui::test]
    fn onboarding_is_suppressed_by_a_marked_preference(cx: &mut TestAppContext) {
        let marked = memory_store();
        let blank = locked(&marked)
            .unwrap()
            .create("codex", "/work/marked")
            .unwrap();
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    let store = marked.clone();
                    cx.new(|cx| Shell::new(store, vec![blank], "/work/marked".into(), None, cx))
                })
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                let id = shell
                    .session_summaries
                    .keys()
                    .copied()
                    .next()
                    .expect("the blank session is listed");
                shell.open(id, window, cx);
                shell.workspace.preferences.theme = "light".into();
                shell.onboarding_if_first_run(window, cx);
                assert!(shell.onboarding.is_none());
            })
            .unwrap();
        cx.run_until_parked();
    }

    #[gpui::test]
    fn onboarding_escape_skips_and_restores_focus(cx: &mut TestAppContext) {
        cx.update(|cx| {
            super::super::bind_keys(cx);
            cx.set_reduce_motion(true);
        });
        let store = memory_store();
        let blank = locked(&store)
            .unwrap()
            .create("codex", "/work/fresh")
            .unwrap();
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    let store = store.clone();
                    let blank = blank.clone();
                    cx.new(|cx| Shell::new(store, vec![blank], "/work/fresh".into(), None, cx))
                })
            })
            .unwrap();
        let composer = window
            .update(cx, |shell, window, cx| {
                shell.open(blank.id, window, cx);
                let input = shell.sessions[&blank.id].read(cx).input.clone();
                window.focus(&input.focus_handle(cx), cx);
                input
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-card").is_some());
        visual.simulate_keystrokes("escape");
        visual.run_until_parked();
        window
            .update(visual, |shell, window, cx| {
                assert!(shell.onboarding.is_none());
                assert!(
                    composer.focus_handle(cx).is_focused(window),
                    "Escape returns focus to the previous control"
                );
                assert!(
                    locked(&shell.store)
                        .unwrap()
                        .setting(STORE_KEY)
                        .unwrap()
                        .is_some(),
                    "Escape counts as skipping onboarding"
                );
            })
            .unwrap();
    }

    #[gpui::test]
    fn onboarding_offers_custom_engine_and_free_api_tier_without_a_builtin_cli(
        cx: &mut TestAppContext,
    ) {
        use native_code_core::engines::{self, Engine, EngineType, LocalServer};
        use std::collections::BTreeMap;

        cx.update(|cx| cx.set_reduce_motion(true));
        let dir = std::env::temp_dir().join(format!(
            "nc-onboarding-custom-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        engines::save_at(
            &dir,
            &[Engine {
                id: "demo".into(),
                name: "Demo Free".into(),
                kind: EngineType::OpenAi,
                command: None,
                args: Vec::new(),
                env: BTreeMap::new(),
                base_url: Some("https://api.example.invalid/v1".into()),
                model: Some("demo-model".into()),
                api_key_ref: None,
                headers: [("X-CE-Free-Only".into(), "true".into())].into(),
            }],
        )
        .unwrap();
        let store = Arc::new(Mutex::new(
            Store::open(&dir.join("native-code.db")).unwrap(),
        ));
        let window = cx
            .update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                            gpui::point(gpui::px(0.), gpui::px(0.)),
                            gpui::size(gpui::px(1200.), gpui::px(1600.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| {
                        let store = store.clone();
                        cx.new(|cx| Shell::new(store, Vec::new(), "/work/fresh".into(), None, cx))
                    },
                )
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        continue_in_local(visual);
        assert!(visual.debug_bounds("onboarding-provider-codex").is_some());
        assert!(
            visual
                .debug_bounds("onboarding-provider-custom:demo")
                .is_some(),
            "configured custom engines are offered even with no CLI installed"
        );
        assert!(visual.debug_bounds("onboarding-free-api-toggle").is_some());

        let custom = visual
            .debug_bounds("onboarding-provider-custom:demo")
            .unwrap();
        visual.simulate_click(custom.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell.workspace.preferences.default_provider.as_deref(),
                    Some("custom:demo")
                );
                assert_eq!(
                    shell
                        .workspace
                        .preferences
                        .default_models
                        .get("custom:demo")
                        .map(String::as_str),
                    None,
                    "selecting the engine keeps the model explicit until chosen or saved"
                );
            })
            .unwrap();
        let model = visual.debug_bounds("onboarding-model-demo-model").unwrap();
        visual.simulate_click(model.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell
                        .workspace
                        .preferences
                        .default_models
                        .get("custom:demo")
                        .map(String::as_str),
                    Some("demo-model")
                );
            })
            .unwrap();

        // Configure a free API tier (gateway headers, no API key) from onboarding.
        let view = window
            .update(visual, |shell, _, _| {
                shell.onboarding.as_ref().unwrap().view.clone()
            })
            .unwrap();
        window
            .update(visual, |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.seed_free_api_form_for_test(
                        [
                            "Free Gateway",
                            "free-gw",
                            "https://api.example.invalid/v1",
                            "free-model",
                            "X-CE-Free-Only=true; X-CE-Pin-Offer=offer-42",
                            "",
                        ],
                        cx,
                    );
                });
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-free-api-form").is_some());
        let save = visual.debug_bounds("onboarding-free-api-save").unwrap();
        visual.simulate_click(save.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell.workspace.preferences.default_provider.as_deref(),
                    Some("custom:free-gw")
                );
                assert_eq!(
                    shell
                        .workspace
                        .preferences
                        .default_models
                        .get("custom:free-gw")
                        .map(String::as_str),
                    Some("free-model")
                );
            })
            .unwrap();
        let saved = engines::load_at(&dir).unwrap();
        let gateway = saved.iter().find(|engine| engine.id == "free-gw").unwrap();
        assert_eq!(gateway.headers["X-CE-Free-Only"], "true");
        assert_eq!(gateway.headers["X-CE-Pin-Offer"], "offer-42");
        assert!(gateway.api_key_ref.is_none());

        // Local free servers can be picked from the same onboarding surface.
        window
            .update(visual, |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.seed_local_for_test(LocalServer {
                        id: "ollama".into(),
                        name: "Ollama".into(),
                        base_url: "http://127.0.0.1:11434/v1".into(),
                        models: vec!["llama3".into()],
                    });
                    cx.notify();
                });
            })
            .unwrap();
        visual.run_until_parked();
        let use_local = visual.debug_bounds("onboarding-local-use-ollama").unwrap();
        visual.simulate_click(use_local.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell.workspace.preferences.default_provider.as_deref(),
                    Some("custom:ollama")
                );
            })
            .unwrap();
        let saved = engines::load_at(&dir).unwrap();
        assert!(
            saved
                .iter()
                .any(|engine| engine.id == "ollama" && engine.api_key_ref.is_none())
        );

        let next = visual.debug_bounds("onboarding-next").unwrap();
        visual.simulate_click(next.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("onboarding-open-marketplace").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn onboarding_malibu_is_the_first_free_preset_and_selects_a_free_model(
        cx: &mut TestAppContext,
    ) {
        use crate::malibu_ui::{test_account, test_auth, test_catalog};
        use native_code_core::engines::{self, Engine, EngineType};
        use native_code_core::malibu::Tier;
        use std::collections::BTreeMap;

        cx.update(|cx| cx.set_reduce_motion(true));
        let dir = std::env::temp_dir().join(format!(
            "nc-onboarding-malibu-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        engines::save_at(
            &dir,
            &[Engine {
                id: "demo".into(),
                name: "Demo Free".into(),
                kind: EngineType::OpenAi,
                command: None,
                args: Vec::new(),
                env: BTreeMap::new(),
                base_url: Some("https://api.example.invalid/v1".into()),
                model: Some("demo-model".into()),
                api_key_ref: None,
                headers: BTreeMap::new(),
            }],
        )
        .unwrap();
        let store = Arc::new(Mutex::new(
            Store::open(&dir.join("native-code.db")).unwrap(),
        ));
        let window = cx
            .update(|cx| {
                cx.open_window(
                    gpui::WindowOptions {
                        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::new(
                            gpui::point(gpui::px(0.), gpui::px(0.)),
                            gpui::size(gpui::px(1200.), gpui::px(1400.)),
                        ))),
                        ..Default::default()
                    },
                    |_, cx| {
                        let store = store.clone();
                        cx.new(|cx| Shell::new(store, Vec::new(), "/work/fresh".into(), None, cx))
                    },
                )
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();

        // Fresh onboarding starts with the account step, then offers Malibu.
        assert!(visual.debug_bounds("onboarding-card").is_some());
        continue_in_local(visual);
        assert!(visual.debug_bounds("malibu-card").is_some());
        assert!(visual.debug_bounds("malibu-connect").is_some());
        assert!(visual.debug_bounds("malibu-login-panel").is_none());

        let view = window
            .update(visual, |shell, _, _| {
                shell.onboarding.as_ref().unwrap().view.clone()
            })
            .unwrap();
        // Connected with a cached catalog: free models, locked tier reasons
        // and harness controls render; Malibu comes before custom engines.
        window
            .update(visual, |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.malibu_seed_for_test(
                        true,
                        Some(test_account(Tier::TestDrive)),
                        Some(test_catalog()),
                        None,
                    );
                    cx.notify();
                });
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("malibu-card").is_some());
        assert!(visual.debug_bounds("malibu-connect").is_none());
        assert!(
            visual
                .debug_bounds("onboarding-provider-custom:demo")
                .is_some()
        );
        let malibu = visual.debug_bounds("malibu-card").unwrap();
        let custom = visual
            .debug_bounds("onboarding-provider-custom:demo")
            .unwrap();
        assert!(
            malibu.top() < custom.top(),
            "Malibu must be the first free preset: {malibu:?} vs {custom:?}"
        );
        assert!(
            visual
                .debug_bounds("malibu-model-gpt-6-luna-free")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("malibu-model-deepseek-v4.1-flash-1214-free")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("malibu-lock-deepseek-v4.1-flash-1214-free")
                .is_some(),
            "the paid-only free route shows the tier reason"
        );
        assert!(
            visual
                .debug_bounds("malibu-lock-deepseek-v4.1-flash-1214-uncensored-free")
                .is_some()
        );
        assert!(visual.debug_bounds("malibu-refresh").is_some());
        assert!(visual.debug_bounds("malibu-reconnect").is_some());
        assert!(visual.debug_bounds("malibu-disconnect").is_some());
        assert!(visual.debug_bounds("malibu-harness").is_some());

        // Selecting the free default wires Pi + malibu/<model> as defaults.
        let luna = visual.debug_bounds("malibu-model-gpt-6-luna-free").unwrap();
        visual.simulate_click(luna.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell.workspace.preferences.default_provider.as_deref(),
                    Some("pi")
                );
                assert_eq!(
                    shell
                        .workspace
                        .preferences
                        .default_models
                        .get("pi")
                        .map(String::as_str),
                    Some("malibu/gpt-6-luna-free")
                );
            })
            .unwrap();
        assert!(
            visual
                .debug_bounds("onboarding-model-malibu/gpt-6-luna-free")
                .is_some(),
            "the selected Malibu model appears as the default model"
        );

        // Clicking a locked route does not change the selection.
        let locked = visual
            .debug_bounds("malibu-model-deepseek-v4.1-flash-1214-free")
            .unwrap();
        visual.simulate_click(locked.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell
                        .workspace
                        .preferences
                        .default_models
                        .get("pi")
                        .map(String::as_str),
                    Some("malibu/gpt-6-luna-free")
                );
            })
            .unwrap();

        // Waiting for browser approval shows the code and cancel action.
        window
            .update(visual, |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.malibu_seed_login_for_test(test_auth());
                    cx.notify();
                });
            })
            .unwrap();
        visual.run_until_parked();
        assert!(visual.debug_bounds("malibu-login-panel").is_some());
        assert!(visual.debug_bounds("malibu-login-code").is_some());
        assert!(visual.debug_bounds("malibu-login-open").is_some());
        let cancel = visual.debug_bounds("malibu-login-cancel").unwrap();
        visual.simulate_click(cancel.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("malibu-login-panel").is_none());

        // Disconnect requires inline confirmation and clears the defaults.
        let disconnect = visual.debug_bounds("malibu-disconnect").unwrap();
        visual.simulate_click(disconnect.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("malibu-disconnect-panel").is_some());
        let keep = visual.debug_bounds("malibu-disconnect-cancel").unwrap();
        visual.simulate_click(keep.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("malibu-disconnect-panel").is_none());
        let disconnect = visual.debug_bounds("malibu-disconnect").unwrap();
        visual.simulate_click(disconnect.center(), Default::default());
        visual.run_until_parked();
        let confirm = visual.debug_bounds("malibu-disconnect-confirm").unwrap();
        visual.simulate_click(confirm.center(), Default::default());
        visual.run_until_parked();
        assert!(visual.debug_bounds("malibu-connect").is_some());
        window
            .update(visual, |shell, _, _| {
                assert_eq!(
                    shell.workspace.preferences.default_provider.as_deref(),
                    Some("codex")
                );
                assert!(
                    shell
                        .workspace
                        .preferences
                        .default_models
                        .get("pi")
                        .is_none()
                );
            })
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[gpui::test]
    fn onboarding_marketplace_cta_opens_apps_and_marks_it_done(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let store = memory_store();
        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    let store = store.clone();
                    cx.new(|cx| Shell::new(store, Vec::new(), "/work/fresh".into(), None, cx))
                })
            })
            .unwrap();
        window
            .update(cx, |shell, window, cx| {
                shell.onboarding_if_first_run(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        cx.refresh().unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.run_until_parked();
        continue_in_local(visual);
        let next = visual.debug_bounds("onboarding-next").unwrap();
        visual.simulate_click(next.center(), Default::default());
        visual.run_until_parked();
        let marketplace = visual.debug_bounds("onboarding-open-marketplace").unwrap();
        visual.simulate_click(marketplace.center(), Default::default());
        visual.run_until_parked();
        window
            .update(visual, |shell, _, _| {
                assert!(shell.onboarding.is_none());
                assert_eq!(
                    shell.active_app_view,
                    Some(crate::workspace::AppView::Marketplace)
                );
                assert!(
                    locked(&shell.store)
                        .unwrap()
                        .setting(STORE_KEY)
                        .unwrap()
                        .is_some()
                );
            })
            .unwrap();
    }
}
