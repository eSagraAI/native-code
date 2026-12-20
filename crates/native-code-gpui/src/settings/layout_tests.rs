use super::*;
use gpui::{
    Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions, point,
    size,
};

fn window(section: Section, cx: &mut TestAppContext) -> WindowHandle<SettingsView> {
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(1200.), px(800.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|cx| {
                    let mut view = SettingsView::new(
                        section,
                        Preferences::default(),
                        SettingsContext::default(),
                        cx,
                    );
                    view.discovery_task = None;
                    view.discovery_loading = false;
                    view
                })
            },
        )
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    window
}

#[gpui::test]
fn workspace_style_is_only_offered_under_the_new_layout(cx: &mut TestAppContext) {
    let window = window(Section::Appearance, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    for classic in [false, true, false] {
        window
            .update(visual, |view, _, cx| {
                view.ctx.classic = classic;
                view.ctx.new_layout_boxy = true;
                cx.notify();
            })
            .unwrap();
        visual.run_until_parked();
        assert_eq!(
            visual
                .debug_bounds("settings-new-layout-style-boxy")
                .is_some(),
            !classic
        );
        assert_eq!(
            visual
                .debug_bounds("settings-new-layout-style-rounded")
                .is_some(),
            !classic
        );
        assert!(
            visual
                .debug_bounds("settings-collapsed-project-rail-hidden")
                .is_none()
        );
    }
}

#[gpui::test]
fn skills_document_has_its_own_full_height_pane_and_compact_actions(cx: &mut TestAppContext) {
    let window = window(Section::Skills, cx);
    window
        .update(cx, |view, _, cx| {
            let path = std::path::PathBuf::from("/project/.agents/skills/review/SKILL.md");
            view.discovery.skills = vec![data::Skill {
                name: "review".into(),
                description: "Review changes".into(),
                path: path.clone(),
                scope: "project".into(),
                provider: "agents".into(),
            }];
            view.skill_preview = Some(path);
            view.skill_preview_text = Some(Ok(skill_document::DocumentData::new(format!(
                "---\nname: review\n---\n# Review\n\n{}",
                "Instructions.\n\n".repeat(150)
            ))));
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let left = visual.debug_bounds("skills-list-scroll").unwrap();
    let right = visual.debug_bounds("skill-preview-pane").unwrap();
    let body = visual.debug_bounds("skill-document").unwrap();
    assert_eq!(left.size.height, px(800.));
    assert_eq!(right.size.height, px(800.));
    assert!(right.left() >= left.right());
    assert!(body.bottom() <= right.bottom());
    assert!(body.size.height > px(600.));
    assert!(visual.debug_bounds("transcript").is_none());
    for id in [
        "skill-preview-action",
        "skill-copy-action",
        "skill-reveal-action",
    ] {
        assert_eq!(
            visual.debug_bounds(id).unwrap().size,
            size(px(20.), px(20.))
        );
    }
    let source = visual
        .debug_bounds("settings-skill-document-source")
        .unwrap();
    assert!(source.size.width < px(100.));
    visual.simulate_click(source.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |view, _, _| {
            assert_eq!(view.prefs.skill_source_paths.len(), 1)
        })
        .unwrap();
    visual.simulate_resize(size(px(700.), px(800.)));
    visual.run_until_parked();
    // Deliver the frame that applies the measured Skills container breakpoint.
    visual.update(|window, cx| {
        window.simulate_next_frame(cx);
    });
    visual.run_until_parked();
    let left = visual.debug_bounds("skills-list-scroll").unwrap();
    let right = visual.debug_bounds("skill-preview-pane").unwrap();
    assert!(
        right.top() >= left.bottom(),
        "list={left:?}, preview={right:?}"
    );
    assert_eq!(left.size.width, px(700.));
    assert_eq!(right.size.width, px(700.));
    assert!(visual.debug_bounds("skill-document").unwrap().size.height > px(200.));
}

#[gpui::test]
fn mono_mascot_is_beside_name_and_sidebar_switch_stays_visible(cx: &mut TestAppContext) {
    let window = window(Section::Monos, cx);
    window
        .update(cx, |view, _, cx| {
            view.ctx.monos = vec![MonoSetting {
                id: "layout-mono".into(),
                name: "Big Boss".into(),
                mascot: "ghost".into(),
                color: 0xee99bb,
                projects: vec!["native-code".into(), "mono-web".into()],
                show: false,
                folders: false,
                archived: false,
                heartbeat_minutes: 30,
                max_active_sessions: 6,
                overrides: Default::default(),
                effective: native_code_core::capabilities::resolve(
                    native_code_core::capabilities::GlobalCapabilities::default(),
                    Default::default(),
                    None,
                ),
            }];
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let mascot = visual.debug_bounds("settings-mono-mascot").unwrap();
    let switch = visual
        .debug_bounds("settings-toggle-mono-sidebar-show")
        .unwrap();
    let reset = visual.debug_bounds("settings-mono-reset").unwrap();
    assert_eq!(mascot.size, size(px(16.), px(16.)));
    assert_eq!(switch.size, size(px(36.), px(20.)));
    let name = visual.debug_bounds("settings-mono-name").unwrap();
    assert!(mascot.right() < name.left());
    assert!(mascot.left() < px(200.));
    assert!(switch.left() > px(800.));
    assert!(switch.right() <= reset.left());
    assert!(reset.right() <= px(1200.));
    assert!((mascot.top() - switch.top()).abs() < px(4.));
    assert!(
        visual
            .debug_bounds("settings-toggle-mono-sidebar-folders")
            .is_none()
    );
    visual.simulate_click(reset.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-management-dialog").is_some());
    window
        .update(visual, |view, window, cx| {
            view.close_management(window, cx);
            cx.notify();
        })
        .unwrap();
    visual.simulate_resize(size(px(700.), px(800.)));
    visual.run_until_parked();
    let switch = visual
        .debug_bounds("settings-toggle-mono-sidebar-show")
        .unwrap();
    assert_eq!(switch.size, size(px(36.), px(20.)));
    assert!(switch.right() <= px(700.));
}

#[gpui::test]
fn sandbox_page_lists_every_provider_with_its_connection_form(cx: &mut TestAppContext) {
    let window = window(Section::Sandbox, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    assert!(
        visual
            .debug_bounds("settings-row-sandbox-enabled")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-toggle-sandbox-tools")
            .is_some()
    );
    for selector in [
        "settings-sandbox-instabox-key",
        "settings-sandbox-instabox-base",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered for a provider that is not connected"
        );
    }
    // Instabox has no separate per-sandbox host field.
    assert!(
        visual
            .debug_bounds("settings-sandbox-instabox-data")
            .is_none()
    );
}

#[gpui::test]
fn connectors_page_shows_toggle_key_field_detection_and_app_cards(cx: &mut TestAppContext) {
    let window = window(Section::Connectors, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    for selector in [
        "settings-toggle-connectors-tools",
        "settings-connectors-composio-key",
        "settings-connectors-save",
        "settings-connectors-test",
        "settings-connectors-direct-github",
        "settings-connectors-direct-google",
        "settings-connectors-filter",
        "settings-connectors-app-github",
        "settings-connectors-status-github",
        "settings-connectors-connect-github",
        "settings-connectors-backend-github-auto",
        "settings-connectors-backend-github-direct",
        "settings-connectors-backend-github-composio",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered on the Connectors page"
        );
    }
    // Apps without a direct backend do not offer a backend selector.
    assert!(
        visual
            .debug_bounds("settings-connectors-backend-slack-auto")
            .is_none()
    );
    // The search field filters the cards.
    window
        .update(visual, |view, _, cx| {
            view.connectors.query = "gmail".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("settings-connectors-app-gmail")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-app-github")
            .is_none()
    );
}

#[gpui::test]
fn connectors_cards_show_status_backend_and_actions(cx: &mut TestAppContext) {
    use native_code_core::connectors::{
        AppView, Backend, BackendPreference, ConnectorsService, Snapshot,
    };
    let window = window(Section::Connectors, cx);
    let mut snapshot = ConnectorsService::default_snapshot();
    for app in &mut snapshot.apps {
        if app.id == "github" {
            app.direct_ready = true;
            app.direct_detail = "Direct MCP via gh auth token".into();
            app.effective_backend = Some(Backend::Direct);
            app.connected = true;
            app.preference = BackendPreference::Auto;
        } else if app.id == "slack" {
            app.effective_backend = Some(Backend::Composio);
            app.composio_connected = true;
            app.composio_account = Some("team".into());
            app.connected = true;
        }
    }
    snapshot.composio_key_saved = true;
    snapshot.composio_ready = true;
    snapshot.direct.github_ready = true;
    snapshot.direct.github_source = Some("gh auth token".into());
    snapshot.direct.github_hint =
        "Direct MCP via the official remote GitHub MCP server (gh auth token).".into();
    assert!(matches!(snapshot.apps[0], AppView { .. }));
    assert!(matches!(snapshot, Snapshot { .. }));
    window
        .update(cx, |view, _, cx| {
            view.connectors.snapshot = Some(snapshot);
            view.connectors.loaded = true;
            view.connectors.oauth_url = Some("https://connect.composio.dev/link/ln_test".into());
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    // Connected direct app: test action, no Connect/Disconnect button.
    assert!(
        visual
            .debug_bounds("settings-connectors-test-github")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-connect-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-disconnect-github")
            .is_none()
    );
    // Connected via Composio: disconnect + test actions, no Connect button.
    assert!(
        visual
            .debug_bounds("settings-connectors-test-slack")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-disconnect-slack")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-connect-slack")
            .is_none()
    );
    // Not connected app still offers Connect.
    assert!(
        visual
            .debug_bounds("settings-connectors-connect-notion")
            .is_some()
    );
    // The OAuth link fallback is rendered.
    assert!(
        visual
            .debug_bounds("settings-connectors-open-oauth")
            .is_some()
    );
    // Backend selector keeps all three preferences on direct-capable apps.
    for selector in [
        "settings-connectors-backend-github-auto",
        "settings-connectors-backend-github-direct",
        "settings-connectors-backend-github-composio",
    ] {
        assert!(visual.debug_bounds(selector).is_some());
    }
    // Slack has no direct backend.
    assert!(
        visual
            .debug_bounds("settings-connectors-backend-slack-auto")
            .is_none()
    );
}

#[gpui::test]
fn archived_bots_list_in_their_own_settings_group_with_restore(cx: &mut TestAppContext) {
    let window = window(Section::Monos, cx);
    let effective = native_code_core::capabilities::resolve(
        native_code_core::capabilities::GlobalCapabilities::default(),
        Default::default(),
        None,
    );
    window
        .update(cx, |view, _, cx| {
            view.ctx.monos = vec![
                MonoSetting {
                    id: "active-mono".into(),
                    name: "Atlas".into(),
                    mascot: "ghost".into(),
                    color: 0x4f8ef7,
                    projects: vec!["repo".into()],
                    show: false,
                    folders: false,
                    archived: false,
                    heartbeat_minutes: 30,
                    max_active_sessions: 6,
                    overrides: Default::default(),
                    effective,
                },
                MonoSetting {
                    id: "archived-mono".into(),
                    name: "Old Atlas".into(),
                    mascot: "rocket".into(),
                    color: 0xee99bb,
                    projects: vec![],
                    show: false,
                    folders: false,
                    archived: true,
                    heartbeat_minutes: 0,
                    max_active_sessions: 4,
                    overrides: Default::default(),
                    effective,
                },
            ];
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-mono-archive").is_some());
    assert!(visual.debug_bounds("settings-mono-restore").is_some());
    assert!(
        visual
            .debug_bounds("settings-mono-sidebar-switch")
            .is_some(),
        "the active Bot keeps its sidebar switch"
    );
}
