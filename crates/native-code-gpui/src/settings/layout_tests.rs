use super::*;
use gpui::{
    Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions, point,
    size,
};

fn window(section: Section, cx: &mut TestAppContext) -> WindowHandle<SettingsView> {
    window_sized(section, 1200., 800., cx)
}

fn tall_window(section: Section, cx: &mut TestAppContext) -> WindowHandle<SettingsView> {
    window_sized(section, 1200., 3600., cx)
}

fn window_sized(
    section: Section,
    width: f32,
    height: f32,
    cx: &mut TestAppContext,
) -> WindowHandle<SettingsView> {
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(width), px(height)),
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

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be rendered"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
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
    let window = tall_window(Section::Connectors, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    for selector in [
        "settings-toggle-connectors-tools",
        "settings-connectors-composio-key",
        "settings-connectors-save",
        "settings-connectors-test",
        "settings-connectors-forget",
        "settings-connectors-direct-github",
        "settings-connectors-direct-google",
        "settings-connectors-filter",
        "settings-connectors-add-custom",
        "settings-connectors-category-all",
        "settings-connectors-category-google",
        "settings-connectors-section-developer",
        "settings-connectors-count-developer",
        "settings-connectors-app-github",
        "settings-connectors-status-github",
        "settings-connectors-connect-github",
        "settings-connectors-menu-github",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered on the Connectors page"
        );
    }
    // Card actions live in the card's popover until it is opened.
    assert!(
        visual
            .debug_bounds("settings-connectors-test-github")
            .is_none()
    );
    click_selector(visual, "settings-connectors-menu-github");
    for selector in [
        "settings-connectors-test-github",
        "settings-connectors-backend-github-auto",
        "settings-connectors-backend-github-direct",
        "settings-connectors-backend-github-composio",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered in the GitHub card menu"
        );
    }
    assert!(
        visual
            .debug_bounds("settings-connectors-disconnect-github")
            .is_none()
    );
    // Apps without a direct backend do not offer a backend selector.
    window
        .update(visual, |view, _, cx| {
            view.connectors.open_menu = Some("slack".into());
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("settings-connectors-test-slack")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-backend-slack-auto")
            .is_none()
    );
    // The search field filters the cards live.
    window
        .update(visual, |view, _, cx| {
            view.connectors.open_menu = None;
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
    assert!(
        visual
            .debug_bounds("settings-connectors-section-developer")
            .is_none()
    );
    // Clearing the search from its inline button restores the full catalog.
    click_selector(visual, "settings-connectors-clear-search");
    window
        .update(visual, |view, _, _| {
            assert!(view.connectors.query.is_empty());
        })
        .unwrap();
    assert!(
        visual
            .debug_bounds("settings-connectors-app-github")
            .is_some()
    );
}

#[gpui::test]
fn connectors_cards_show_status_backend_and_actions(cx: &mut TestAppContext) {
    use native_code_core::connectors::{
        AppView, Backend, BackendPreference, ConnectorsService, Snapshot,
    };
    let window = tall_window(Section::Connectors, cx);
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
    // Connected direct app: no Connect button and no overflow menu before opening
    // the status pill; its actions are behind the connected status.
    assert!(
        visual
            .debug_bounds("settings-connectors-connect-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-menu-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-test-github")
            .is_none()
    );
    // Connected via Composio and disconnected apps keep their respective CTAs.
    assert!(
        visual
            .debug_bounds("settings-connectors-connect-slack")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-connect-notion")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-open-oauth")
            .is_some()
    );
    // Clicking the connected status opens the actions popover.
    click_selector(visual, "settings-connectors-status-github");
    assert!(
        visual
            .debug_bounds("settings-connectors-test-github")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-disconnect-github")
            .is_none()
    );
    // Backend selector keeps all three preferences on direct-capable apps.
    for selector in [
        "settings-connectors-backend-github-auto",
        "settings-connectors-backend-github-direct",
        "settings-connectors-backend-github-composio",
    ] {
        assert!(visual.debug_bounds(selector).is_some());
    }
    // Slack has no direct backend; connected via Composio it offers Disconnect.
    window
        .update(visual, |view, _, cx| {
            view.connectors.open_menu = Some("slack".into());
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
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
            .debug_bounds("settings-connectors-backend-slack-auto")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-connect-slack")
            .is_none()
    );
}

#[gpui::test]
fn connectors_catalog_groups_sections_and_filters_live(cx: &mut TestAppContext) {
    let window = tall_window(Section::Connectors, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    // Sections are grouped in catalog order with their preview cards.
    for (section, count, see_all) in [
        (
            "settings-connectors-section-developer",
            "settings-connectors-count-developer",
            "settings-connectors-see-all-developer",
        ),
        (
            "settings-connectors-section-google",
            "settings-connectors-count-google",
            "settings-connectors-see-all-google",
        ),
        (
            "settings-connectors-section-communication",
            "settings-connectors-count-communication",
            "settings-connectors-see-all-communication",
        ),
        (
            "settings-connectors-section-productivity",
            "settings-connectors-count-productivity",
            "settings-connectors-see-all-productivity",
        ),
        (
            "settings-connectors-section-project",
            "settings-connectors-count-project",
            "settings-connectors-see-all-project",
        ),
        (
            "settings-connectors-section-design",
            "settings-connectors-count-design",
            "settings-connectors-see-all-design",
        ),
        (
            "settings-connectors-section-storage",
            "settings-connectors-count-storage",
            "settings-connectors-see-all-storage",
        ),
        (
            "settings-connectors-section-crm",
            "settings-connectors-count-crm",
            "settings-connectors-see-all-crm",
        ),
        (
            "settings-connectors-section-support",
            "settings-connectors-count-support",
            "settings-connectors-see-all-support",
        ),
        (
            "settings-connectors-section-finance",
            "settings-connectors-count-finance",
            "settings-connectors-see-all-finance",
        ),
    ] {
        assert!(visual.debug_bounds(section).is_some(), "missing {section}");
        assert!(visual.debug_bounds(count).is_some(), "missing {count}");
        assert!(visual.debug_bounds(see_all).is_some(), "missing {see_all}");
    }
    // Long categories preview four cards until "See all" is used.
    assert!(
        visual
            .debug_bounds("settings-connectors-app-microsoft_365")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-app-airtable")
            .is_none()
    );
    click_selector(visual, "settings-connectors-see-all-productivity");
    assert!(
        visual
            .debug_bounds("settings-connectors-app-airtable")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-app-calendly")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-section-developer")
            .is_none()
    );
    assert!(visual.debug_bounds("settings-connectors-summary").is_some());
    window
        .update(visual, |view, _, _| {
            assert_eq!(view.connectors.category, "productivity");
        })
        .unwrap();
    // Clicking the active section's link returns to the full catalog.
    click_selector(visual, "settings-connectors-see-all-productivity");
    assert!(
        visual
            .debug_bounds("settings-connectors-section-developer")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-app-airtable")
            .is_none()
    );
    // Category chips filter without the old select.
    click_selector(visual, "settings-connectors-category-google");
    assert!(
        visual
            .debug_bounds("settings-connectors-app-googlesheets")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-section-developer")
            .is_none()
    );
    click_selector(visual, "settings-connectors-category-all");
    // A query that matches one section hides the other chips and shows the section.
    window
        .update(visual, |view, _, cx| {
            view.connectors.query = "slack".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("settings-connectors-app-slack")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-section-communication")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-section-google")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-category-all")
            .is_none()
    );
    // No matches leaves a clean empty state with a clear action.
    window
        .update(visual, |view, _, cx| {
            view.connectors.query = "zzz-no-such-app".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-connectors-empty").is_some());
    assert!(
        visual
            .debug_bounds("settings-connectors-section-developer")
            .is_none()
    );
    click_selector(visual, "settings-connectors-clear-filters");
    window
        .update(visual, |view, _, _| {
            assert!(view.connectors.query.is_empty());
            assert!(view.connectors.category.is_empty());
        })
        .unwrap();
    assert!(
        visual
            .debug_bounds("settings-connectors-app-github")
            .is_some()
    );
}

#[gpui::test]
fn connectors_cards_cover_loading_busy_error_and_grid_columns(cx: &mut TestAppContext) {
    let window = tall_window(Section::Connectors, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    // Wide Settings: two columns inside a category section.
    let github = visual
        .debug_bounds("settings-connectors-app-github")
        .unwrap();
    let bitbucket = visual
        .debug_bounds("settings-connectors-app-bitbucket")
        .unwrap();
    assert!(github.left() < bitbucket.left());
    assert!((github.top() - bitbucket.top()).abs() < px(2.));
    // Narrow Settings: the same cards stack in one column.
    visual.simulate_resize(size(px(680.), px(3600.)));
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        visual.run_until_parked();
    }
    let github = visual
        .debug_bounds("settings-connectors-app-github")
        .unwrap();
    let bitbucket = visual
        .debug_bounds("settings-connectors-app-bitbucket")
        .unwrap();
    assert_eq!(github.left(), bitbucket.left());
    assert!(bitbucket.top() > github.bottom());
    // Busy card: spinner/disabled connect CTA replaces the overflow menu.
    window
        .update(visual, |view, _, cx| {
            view.connectors.busy = Some("Starting the connection for github…".into());
            view.connectors.busy_app = Some("github".into());
            view.connectors.card_error = Some(("slack".into(), "Composio timed out.".into()));
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-connectors-busy").is_some());
    assert!(
        visual
            .debug_bounds("settings-connectors-connect-github")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-menu-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("settings-connectors-error-slack")
            .is_some()
    );
    // Snapshot error banner with retry; initial load shows the skeleton instead of sections.
    window
        .update(visual, |view, _, cx| {
            view.connectors.busy = None;
            view.connectors.busy_app = None;
            view.connectors.error = Some("Could not read connectors.json".into());
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("settings-connectors-snapshot-error")
            .is_some()
    );
    assert!(visual.debug_bounds("settings-connectors-retry").is_some());
    window
        .update(visual, |view, _, cx| {
            view.connectors.error = None;
            view.connectors.snapshot = None;
            view.connectors.loading = true;
            view.connectors.loaded = false;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-connectors-loading").is_some());
    assert!(
        visual
            .debug_bounds("settings-connectors-section-developer")
            .is_none()
    );
    // The subtle "Add custom" action leads to the MCP settings page.
    window
        .update(visual, |view, _, cx| {
            view.connectors.loading = false;
            view.connectors.snapshot =
                Some(native_code_core::connectors::ConnectorsService::default_snapshot());
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    click_selector(visual, "settings-connectors-add-custom");
    window
        .update(visual, |view, _, _| {
            assert_eq!(view.section, Section::Mcp);
        })
        .unwrap();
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
