//! Surface tests for Marketplace → Apps: the catalog, card actions, the
//! header connection-settings disclosure and its loading/busy/error states.
use super::*;
use gpui::{
    Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions, point,
    size,
};
use std::sync::{Arc, Mutex};

struct Harness {
    window: WindowHandle<Marketplace>,
    opened: Arc<Mutex<Vec<MarketplaceEvent>>>,
    _subscription: Subscription,
}

fn open(cx: &mut TestAppContext) -> Harness {
    let opened = Arc::new(Mutex::new(Vec::new()));
    let sink = opened.clone();
    let (view, subscription) = cx.update(|cx| {
        let view = cx.new(Marketplace::new);
        let subscription = cx.subscribe(&view, move |_, event: &MarketplaceEvent, _| {
            sink.lock().unwrap().push(*event);
        });
        (view, subscription)
    });
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(1200.), px(3600.)),
                ))),
                ..Default::default()
            },
            |_, _| view,
        )
        .unwrap()
    });
    cx.refresh().unwrap();
    cx.run_until_parked();
    Harness {
        window,
        opened,
        _subscription: subscription,
    }
}

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be rendered"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
}

#[gpui::test]
fn marketplace_shows_apps_and_reveals_connection_settings_from_its_header(cx: &mut TestAppContext) {
    let harness = open(cx);
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    for selector in [
        "marketplace",
        "marketplace-header",
        "marketplace-apps-section",
        "marketplace-apps-count",
        "marketplace-connection-settings",
        "marketplace-connectors-filter",
        "marketplace-connectors-add-custom",
        "marketplace-connectors-category-all",
        "marketplace-connectors-category-google",
        "marketplace-connectors-section-developer",
        "marketplace-connectors-count-developer",
        "marketplace-connectors-app-github",
        "marketplace-connectors-status-github",
        "marketplace-connectors-connect-github",
        "marketplace-connectors-menu-github",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered on the Marketplace page"
        );
    }
    // Connection settings (Composio key + direct detection) stay collapsed
    // until the Apps header action opens them.
    assert!(
        visual
            .debug_bounds("marketplace-connection-panel")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-composio-key")
            .is_none()
    );
    click_selector(visual, "marketplace-connection-settings");
    for selector in [
        "marketplace-connection-panel",
        "marketplace-connectors-composio-key",
        "marketplace-connectors-save",
        "marketplace-connectors-test",
        "marketplace-connectors-forget",
        "marketplace-connectors-direct-github",
        "marketplace-connectors-direct-google",
        "marketplace-connectors-redetect",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered in the header connection panel"
        );
    }
    // Collapsing puts the catalog back at the top.
    click_selector(visual, "marketplace-connection-settings");
    assert!(
        visual
            .debug_bounds("marketplace-connection-panel")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-github")
            .is_some()
    );

    // Card actions live in the card's popover until opened.
    assert!(
        visual
            .debug_bounds("marketplace-connectors-test-github")
            .is_none()
    );
    click_selector(visual, "marketplace-connectors-menu-github");
    for selector in [
        "marketplace-connectors-test-github",
        "marketplace-connectors-backend-github-auto",
        "marketplace-connectors-backend-github-direct",
        "marketplace-connectors-backend-github-composio",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "{selector} should be rendered in the GitHub card menu"
        );
    }
    assert!(
        visual
            .debug_bounds("marketplace-connectors-disconnect-github")
            .is_none()
    );
    // Apps without a direct backend do not offer a backend selector.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.open_menu = Some("slack".into());
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-test-slack")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-backend-slack-auto")
            .is_none()
    );
    // The search field filters the cards live.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.open_menu = None;
            view.connectors.query = "gmail".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-gmail")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-developer")
            .is_none()
    );
    click_selector(visual, "marketplace-connectors-clear-search");
    harness
        .window
        .update(visual, |view, _, _| {
            assert!(view.connectors.query.is_empty());
        })
        .unwrap();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-github")
            .is_some()
    );
    // Add custom asks the shell for Settings → MCP.
    click_selector(visual, "marketplace-connectors-add-custom");
    assert_eq!(
        harness.opened.lock().unwrap().as_slice(),
        &[MarketplaceEvent::OpenSettings(Section::Mcp)]
    );
}

#[gpui::test]
fn marketplace_cards_show_status_backend_and_actions(cx: &mut TestAppContext) {
    use native_code_core::connectors::{
        AppView, Backend, BackendPreference, ConnectorsService, Snapshot,
    };
    let harness = open(cx);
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
    harness
        .window
        .update(cx, |view, _, cx| {
            view.connectors.snapshot = Some(snapshot);
            view.connectors.loaded = true;
            view.connectors.oauth_url = Some("https://connect.composio.dev/link/ln_test".into());
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-connect-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-menu-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-test-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-connect-slack")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-connect-notion")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-open-oauth")
            .is_some()
    );
    click_selector(visual, "marketplace-connectors-status-github");
    assert!(
        visual
            .debug_bounds("marketplace-connectors-test-github")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-disconnect-github")
            .is_none()
    );
    for selector in [
        "marketplace-connectors-backend-github-auto",
        "marketplace-connectors-backend-github-direct",
        "marketplace-connectors-backend-github-composio",
    ] {
        assert!(visual.debug_bounds(selector).is_some());
    }
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.open_menu = Some("slack".into());
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-test-slack")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-disconnect-slack")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-backend-slack-auto")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-connect-slack")
            .is_none()
    );
}

#[gpui::test]
fn marketplace_catalog_groups_sections_and_filters_live(cx: &mut TestAppContext) {
    let harness = open(cx);
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.run_until_parked();
    for (section, count, see_all) in [
        (
            "marketplace-connectors-section-developer",
            "marketplace-connectors-count-developer",
            "marketplace-connectors-see-all-developer",
        ),
        (
            "marketplace-connectors-section-google",
            "marketplace-connectors-count-google",
            "marketplace-connectors-see-all-google",
        ),
        (
            "marketplace-connectors-section-communication",
            "marketplace-connectors-count-communication",
            "marketplace-connectors-see-all-communication",
        ),
        (
            "marketplace-connectors-section-productivity",
            "marketplace-connectors-count-productivity",
            "marketplace-connectors-see-all-productivity",
        ),
        (
            "marketplace-connectors-section-project",
            "marketplace-connectors-count-project",
            "marketplace-connectors-see-all-project",
        ),
        (
            "marketplace-connectors-section-design",
            "marketplace-connectors-count-design",
            "marketplace-connectors-see-all-design",
        ),
        (
            "marketplace-connectors-section-storage",
            "marketplace-connectors-count-storage",
            "marketplace-connectors-see-all-storage",
        ),
        (
            "marketplace-connectors-section-crm",
            "marketplace-connectors-count-crm",
            "marketplace-connectors-see-all-crm",
        ),
        (
            "marketplace-connectors-section-support",
            "marketplace-connectors-count-support",
            "marketplace-connectors-see-all-support",
        ),
        (
            "marketplace-connectors-section-finance",
            "marketplace-connectors-count-finance",
            "marketplace-connectors-see-all-finance",
        ),
    ] {
        assert!(visual.debug_bounds(section).is_some(), "missing {section}");
        assert!(visual.debug_bounds(count).is_some(), "missing {count}");
        assert!(visual.debug_bounds(see_all).is_some(), "missing {see_all}");
    }
    // Long categories preview four cards until "See all" is used.
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-microsoft_365")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-airtable")
            .is_none()
    );
    click_selector(visual, "marketplace-connectors-see-all-productivity");
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-airtable")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-calendly")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-developer")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-summary")
            .is_some()
    );
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.connectors.category, "productivity");
        })
        .unwrap();
    // Clicking the active section's link returns to the full catalog.
    click_selector(visual, "marketplace-connectors-see-all-productivity");
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-developer")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-airtable")
            .is_none()
    );
    // Category chips filter without a select.
    click_selector(visual, "marketplace-connectors-category-google");
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-googlesheets")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-developer")
            .is_none()
    );
    click_selector(visual, "marketplace-connectors-category-all");
    // Search results render in one curated-first section; a query matching
    // one category hides the other chips.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.query = "slack".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-slack")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-search")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-google")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-category-all")
            .is_none()
    );
    // No matches leaves a clean empty state with a clear action.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.query = "zzz-no-such-app".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-empty")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-developer")
            .is_none()
    );
    click_selector(visual, "marketplace-connectors-clear-filters");
    harness
        .window
        .update(visual, |view, _, _| {
            assert!(view.connectors.query.is_empty());
            assert!(view.connectors.category.is_empty());
        })
        .unwrap();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-github")
            .is_some()
    );
}

#[gpui::test]
fn marketplace_cards_cover_loading_busy_error_and_grid_columns(cx: &mut TestAppContext) {
    let harness = open(cx);
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.run_until_parked();
    // Wide Marketplace: two columns inside a category section.
    let github = visual
        .debug_bounds("marketplace-connectors-app-github")
        .unwrap();
    let bitbucket = visual
        .debug_bounds("marketplace-connectors-app-bitbucket")
        .unwrap();
    assert!(github.left() < bitbucket.left());
    assert!((github.top() - bitbucket.top()).abs() < px(2.));
    // Narrow Marketplace: the same cards stack in one column.
    visual.simulate_resize(size(px(680.), px(3600.)));
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| {
            window.simulate_next_frame(cx);
        });
        visual.run_until_parked();
    }
    let github = visual
        .debug_bounds("marketplace-connectors-app-github")
        .unwrap();
    let bitbucket = visual
        .debug_bounds("marketplace-connectors-app-bitbucket")
        .unwrap();
    assert_eq!(github.left(), bitbucket.left());
    assert!(bitbucket.top() > github.bottom());
    // Busy card: spinner/disabled CTA replaces the overflow menu.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.busy = Some("Starting the connection for github…".into());
            view.connectors.busy_app = Some("github".into());
            view.connectors.card_error = Some(("slack".into(), "Composio timed out.".into()));
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("marketplace-connectors-busy").is_some());
    assert!(
        visual
            .debug_bounds("marketplace-connectors-connect-github")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-menu-github")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-error-slack")
            .is_some()
    );
    // Snapshot error banner with retry; initial load shows the skeleton.
    harness
        .window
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
            .debug_bounds("marketplace-connectors-snapshot-error")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-retry")
            .is_some()
    );
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.error = None;
            view.connectors.snapshot = None;
            view.connectors.loading = true;
            view.connectors.loaded = false;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-loading")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-developer")
            .is_none()
    );
    // The error state for a locked Vault points to Settings → Vault.
    harness
        .window
        .update(visual, |view, _, cx| {
            let mut snapshot = native_code_core::connectors::ConnectorsService::default_snapshot();
            snapshot.composio_error = Some("The Vault is locked. Unlock it to continue.".into());
            snapshot.composio_key_saved = true;
            view.connectors.loading = false;
            view.connectors.snapshot = Some(snapshot);
            view.connection_settings_open = true;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-composio-error")
            .is_some()
    );
    click_selector(visual, "marketplace-connectors-open-vault");
    assert_eq!(
        harness.opened.lock().unwrap().as_slice(),
        &[MarketplaceEvent::OpenSettings(Section::Vault)]
    );
}

fn remote_app(
    base: &AppView,
    id: &str,
    name: &str,
    description: &str,
    category: &str,
    category_label: &str,
    monogram: &str,
) -> AppView {
    let mut app = base.clone();
    app.id = id.into();
    app.name = name.into();
    app.description = description.into();
    app.category = category.into();
    app.category_label = category_label.into();
    app.composio_slug = id.into();
    app.monogram = monogram.into();
    app.featured = false;
    app.direct_supported = false;
    app.direct_ready = false;
    app.direct_detail.clear();
    app.composio_connected = false;
    app.composio_account = None;
    app.composio_account_id = None;
    app.composio_accounts.clear();
    app.effective_backend = Some(Backend::Composio);
    app.connected = false;
    app.preference = BackendPreference::Auto;
    app.logo_url = Some(format!("https://logos.composio.dev/api/{id}"));
    app
}

#[gpui::test]
fn marketplace_search_reaches_remote_catalog_and_shows_catalog_states(cx: &mut TestAppContext) {
    let harness = open(cx);
    let mut snapshot = ConnectorsService::default_snapshot();
    let base = snapshot
        .apps
        .iter()
        .find(|app| app.id == "googlecalendar")
        .unwrap()
        .clone();
    let calendar_sync = remote_app(
        &base,
        "calendar_sync",
        "Calendar Sync",
        "Syncs calendars and scheduling across tools.",
        "productivity",
        "Productivity",
        "CS",
    );
    let twilio = remote_app(
        &base,
        "twilio",
        "Twilio",
        "Send SMS and voice messages.",
        "communication",
        "Communication",
        "TW",
    );
    snapshot.apps.push(calendar_sync);
    snapshot.apps.push(twilio);
    snapshot.catalog_remote_apps = 2;
    snapshot.catalog_fetched_at_ms = Some(1_700_000_000_000);
    snapshot.catalog_stale = false;
    harness
        .window
        .update(cx, |view, _, cx| {
            view.connectors.snapshot = Some(snapshot);
            view.connectors.loaded = true;
            view.connectors.loading = false;
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.run_until_parked();
    // Default browsing stays curated and scannable; remote apps are searched.
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-github")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-twilio")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-catalog-hint")
            .is_some()
    );

    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.query = "twilio".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-section-search")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-twilio")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-connect-twilio")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-github")
            .is_none()
    );

    // Curated matches render before remote ones.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.query = "scheduling".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    let curated = visual
        .debug_bounds("marketplace-connectors-app-googlecalendar")
        .unwrap();
    let remote = visual
        .debug_bounds("marketplace-connectors-app-calendar_sync")
        .unwrap();
    assert!(
        curated.left() < remote.left(),
        "curated bounds {curated:?} should be left of remote {remote:?}"
    );

    // Catalog error keeps curated apps visible and offers retry.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.query.clear();
            if let Some(snapshot) = view.connectors.snapshot.as_mut() {
                snapshot.catalog_error = Some("cannot reach backend.composio.dev: offline".into());
                snapshot.catalog_stale = true;
            }
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-catalog-error")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-catalog-retry")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-github")
            .is_some()
    );

    // Background refresh shows an inline loading state.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.loading = true;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-catalog-loading")
            .is_some()
    );

    // No matches leaves the empty state.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.loading = false;
            view.connectors.query = "zzz-remote".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-empty")
            .is_some()
    );
}

#[gpui::test]
fn marketplace_popover_shows_accounts_active_and_connect_another(cx: &mut TestAppContext) {
    use native_code_core::connectors::AccountView;
    let harness = open(cx);
    let mut snapshot = ConnectorsService::default_snapshot();
    if let Some(slack) = snapshot.apps.iter_mut().find(|app| app.id == "slack") {
        slack.connected = true;
        slack.composio_connected = true;
        slack.effective_backend = Some(Backend::Composio);
        slack.composio_account = Some("Personal".into());
        slack.composio_account_id = Some("ca_personal".into());
        slack.composio_accounts = vec![
            AccountView {
                id: "ca_personal".into(),
                label: "Personal".into(),
                alias: Some("Personal".into()),
                display_name: Some("me@example.com".into()),
                status: "ACTIVE".into(),
                active: true,
                disabled: false,
            },
            AccountView {
                id: "ca_work".into(),
                label: "Trabajo".into(),
                alias: Some("Trabajo".into()),
                display_name: None,
                status: "ACTIVE".into(),
                active: false,
                disabled: false,
            },
            AccountView {
                id: "ca_old".into(),
                label: "Old".into(),
                alias: Some("Old".into()),
                display_name: None,
                status: "EXPIRED".into(),
                active: false,
                disabled: false,
            },
        ];
    }
    harness
        .window
        .update(cx, |view, _, cx| {
            view.connectors.snapshot = Some(snapshot);
            view.connectors.loaded = true;
            view.connectors.loading = false;
            view.connectors.open_menu = Some("slack".into());
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.run_until_parked();
    for selector in [
        "marketplace-connectors-account-slack-ca_personal",
        "marketplace-connectors-account-slack-ca_work",
        "marketplace-connectors-account-slack-ca_old",
        "marketplace-connectors-account-active-slack-ca_personal",
        "marketplace-connectors-alias-slack",
        "marketplace-connectors-connect-another-slack",
        "marketplace-connectors-test-slack",
        "marketplace-connectors-disconnect-slack",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "missing {selector}"
        );
    }
    assert!(
        visual
            .debug_bounds("marketplace-connectors-account-active-slack-ca_work")
            .is_none()
    );

    // Changing the active account in the snapshot moves the Active badge.
    harness
        .window
        .update(visual, |view, _, cx| {
            if let Some(snapshot) = view.connectors.snapshot.as_mut()
                && let Some(slack) = snapshot.apps.iter_mut().find(|app| app.id == "slack")
            {
                slack.composio_account = Some("Trabajo".into());
                slack.composio_account_id = Some("ca_work".into());
                for account in &mut slack.composio_accounts {
                    account.active = account.id == "ca_work";
                }
            }
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-account-active-slack-ca_work")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-account-active-slack-ca_personal")
            .is_none()
    );
}
