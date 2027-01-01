//! Surface tests for Marketplace → Apps: the catalog, card actions, the
//! header connection-settings disclosure and its loading/busy/error states.
use super::*;
use gpui::{
    Bounds, TestAppContext, VisualTestContext, WindowBounds, WindowHandle, WindowOptions, point,
    size,
};
use native_code_core::skills::catalog::SkillSort;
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
            sink.lock().unwrap().push(event.clone());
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
        "marketplace-connectors-cloudflare",
        "marketplace-connectors-cloudflare-status",
        "marketplace-connectors-cloudflare-save",
        "marketplace-connectors-cloudflare-test",
        "marketplace-connectors-cloudflare-forget",
        "marketplace-connectors-cloudflare-link",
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
            view.connectors.snapshot = Some(std::sync::Arc::new(snapshot));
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
fn marketplace_cloudflare_card_detail_and_token_states(cx: &mut TestAppContext) {
    let harness = open(cx);
    let mut snapshot = ConnectorsService::default_snapshot();
    for app in &mut snapshot.apps {
        if app.id == "cloudflare" {
            app.direct_ready = true;
            app.direct_detail =
                "Direct MCP via the official remote Cloudflare MCP server (Vault).".into();
            app.effective_backend = Some(Backend::Direct);
            app.connected = true;
            app.preference = BackendPreference::Auto;
        }
    }
    snapshot.cloudflare_token_saved = true;
    snapshot.direct.cloudflare_ready = true;
    snapshot.direct.cloudflare_source = Some("Vault".into());
    snapshot.direct.cloudflare_hint =
        "Direct MCP via the official remote Cloudflare MCP server (Vault).".into();
    harness
        .window
        .update(cx, |view, _, cx| {
            view.connectors.snapshot = Some(std::sync::Arc::new(snapshot));
            view.connectors.loaded = true;
            view.connectors.loading = false;
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.run_until_parked();
    // Cloudflare is in the Developer section; "See all" reveals it (6 apps).
    click_selector(visual, "marketplace-connectors-see-all-developer");
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-cloudflare")
            .is_some()
    );
    // Connected via direct MCP shows the status pill, not a Connect button.
    assert!(
        visual
            .debug_bounds("marketplace-connectors-connect-cloudflare")
            .is_none()
    );
    click_selector(visual, "marketplace-connectors-status-cloudflare");
    for selector in [
        "marketplace-connectors-backend-cloudflare-auto",
        "marketplace-connectors-backend-cloudflare-direct",
        "marketplace-connectors-backend-cloudflare-composio",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }
    assert!(!has_selector(
        visual,
        "marketplace-connectors-connect-another-cloudflare"
    ));
    // Close the popover before leaving the card for its detail page.
    click_selector(visual, "marketplace-connectors-status-cloudflare");
    // Detail page exposes the masked token block and test action.
    click_selector(visual, "marketplace-connectors-details-cloudflare");
    for selector in [
        "marketplace-detail",
        "marketplace-detail-title",
        "marketplace-detail-primary",
        "marketplace-connectors-cloudflare",
        "marketplace-connectors-cloudflare-status",
        "marketplace-connectors-cloudflare-save",
        "marketplace-connectors-cloudflare-test",
        "marketplace-connectors-cloudflare-forget",
        "marketplace-connectors-cloudflare-link",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }
    // A successful probe shows its message inline; a missing token hides it.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.cloudflare_validated =
                Some("Cloudflare MCP is ready (cloudflare-mcp: 12 tools available).".into());
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(has_selector(
        visual,
        "marketplace-connectors-cloudflare-validated"
    ));
    // Not connected / saved-only states render the actionable hint and disable
    // Forget when nothing is stored.
    let mut missing = ConnectorsService::default_snapshot();
    for app in &mut missing.apps {
        if app.id == "cloudflare" {
            app.direct_ready = false;
            app.direct_detail = "Not detected. Add a Cloudflare API token in Marketplace → Apps → Cloudflare, or set CLOUDFLARE_API_TOKEN / CF_API_TOKEN. Without it, Native Code falls back to Composio."
                .into();
            app.effective_backend = Some(Backend::Composio);
            app.fallback = true;
            app.connected = false;
        }
    }
    missing.direct.cloudflare_hint =
        "Not detected. Add a Cloudflare API token in Marketplace → Apps → Cloudflare, or set CLOUDFLARE_API_TOKEN / CF_API_TOKEN. Without it, Native Code falls back to Composio."
            .into();
    harness
        .window
        .update(visual, |view, _, cx| {
            view.detail = Some(MarketplaceDetail::App("cloudflare".into()));
            view.connectors.cloudflare_validated = None;
            view.connectors.snapshot = Some(std::sync::Arc::new(missing));
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(has_selector(visual, "marketplace-connectors-cloudflare"));
    assert!(has_selector(
        visual,
        "marketplace-connectors-cloudflare-save"
    ));
    assert!(!has_selector(
        visual,
        "marketplace-connectors-cloudflare-validated"
    ));
    // Back to the catalog: a cloudflare search matches the curated app.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.detail = None;
            view.connectors.query = "cloudflare".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-cloudflare")
            .is_some()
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
            view.connectors.snapshot = Some(std::sync::Arc::new(snapshot));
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
            view.connectors.snapshot = Some(std::sync::Arc::new(snapshot));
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
            let mut snapshot = (**view.connectors.snapshot.as_ref().expect("snapshot set")).clone();
            snapshot.catalog_error = Some("cannot reach backend.composio.dev: offline".into());
            snapshot.catalog_stale = true;
            view.connectors.snapshot = Some(std::sync::Arc::new(snapshot));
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
            view.connectors.snapshot = Some(std::sync::Arc::new(snapshot));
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
            let mut snapshot = (**view.connectors.snapshot.as_ref().expect("snapshot set")).clone();
            if let Some(slack) = snapshot.apps.iter_mut().find(|app| app.id == "slack") {
                slack.composio_account = Some("Trabajo".into());
                slack.composio_account_id = Some("ca_work".into());
                for account in &mut slack.composio_accounts {
                    account.active = account.id == "ca_work";
                }
            }
            view.connectors.snapshot = Some(std::sync::Arc::new(snapshot));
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

fn has_selector(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    visual.debug_bounds(selector).is_some()
}

fn click_selector_string(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be rendered"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
}

fn settle(visual: &mut VisualTestContext) {
    for _ in 0..4 {
        visual.run_until_parked();
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "nc-marketplace-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_md_skill(
    base: &std::path::Path,
    folder: &str,
    name: &str,
    description: &str,
) -> std::path::PathBuf {
    let dir = base.join(folder).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("SKILL.md");
    std::fs::write(
        &path,
        format!("---\nname: {name}\ndescription: {description}\n---\n# {name}\n\nBody for {name}."),
    )
    .unwrap();
    path
}

fn skill_def(
    name: &str,
    description: &str,
    tags: &[&str],
) -> native_code_core::skills::library::SkillDefinition {
    native_code_core::skills::library::SkillDefinition {
        name: name.into(),
        description: description.into(),
        version: "1.2.0".into(),
        tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        author: Some("Native Code".into()),
        instructions: format!("# {name}\n\nDo the {name} job well."),
        ..Default::default()
    }
}

fn skill_fixture(tag: &str) -> (std::path::PathBuf, SkillScope, std::path::PathBuf) {
    let dir = temp_dir(tag);
    let project = dir.join("project");
    let home = dir.join("home");
    let library_root = dir.join("data/skills-library");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    native_code_core::skills::library::install(
        &library_root,
        &[
            skill_def(
                "release-notes",
                "Draft release notes from merged work",
                &["docs"],
            ),
            skill_def("mysql", "Inspect slow database queries", &["database"]),
        ],
        1_000,
    )
    .unwrap();
    write_md_skill(
        &project,
        ".agents/skills",
        "review",
        "Review pending changes",
    );
    write_md_skill(
        &home,
        ".claude/skills",
        "weekly-report",
        "Summarize the week",
    );
    let scope = SkillScope {
        project,
        home: Some(home),
        library_root: Some(library_root.clone()),
        disabled_paths: Vec::new(),
    };
    (dir, scope, library_root)
}

#[gpui::test]
fn marketplace_tabs_switch_between_apps_skills_and_templates(cx: &mut TestAppContext) {
    let harness = open(cx);
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    for selector in [
        "marketplace-tabs",
        "marketplace-tab-apps",
        "marketplace-tab-skills",
        "marketplace-tab-templates",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "missing {selector}"
        );
    }
    click_selector(visual, "marketplace-tab-skills");
    assert!(has_selector(visual, "marketplace-skills-section"));
    assert!(has_selector(visual, "marketplace-skills-toolbar"));
    assert!(!has_selector(visual, "marketplace-apps-section"));
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.tab, MarketplaceTab::Skills);
            assert_eq!(view.detail, None);
        })
        .unwrap();
    click_selector(visual, "marketplace-tab-templates");
    assert!(has_selector(visual, "marketplace-templates-section"));
    assert!(!has_selector(visual, "marketplace-skills-section"));
    for selector in [
        "marketplace-templates-card-find-critical-bugs",
        "marketplace-templates-section-review",
        "marketplace-templates-count-review",
        "marketplace-templates-category-popular",
        "marketplace-templates-sort",
        "marketplace-templates-open",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.tab, MarketplaceTab::Templates)
        })
        .unwrap();
    click_selector(visual, "marketplace-tab-apps");
    assert!(has_selector(visual, "marketplace-apps-section"));
    assert!(has_selector(visual, "marketplace-connectors-app-github"));
    assert!(!has_selector(visual, "marketplace-templates-section"));
}

#[gpui::test]
fn marketplace_skills_catalog_filters_toggles_and_opens_detail(cx: &mut TestAppContext) {
    let (dir, scope, library_root) = skill_fixture("skills");
    let harness = open(cx);
    harness
        .window
        .update(cx, |view, _, cx| {
            view.set_skill_scope(scope.clone(), cx);
            view.select_tab(MarketplaceTab::Skills, cx);
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    settle(visual);
    for selector in [
        "marketplace-skills-section",
        "marketplace-skills-section-installed",
        "marketplace-skills-section-project",
        "marketplace-skills-section-personal",
        "marketplace-skills-count-installed",
        "marketplace-skill-card-library-release-notes",
        "marketplace-skill-card-library-mysql",
        "marketplace-skill-card-file-review",
        "marketplace-skill-card-file-weekly-report",
        "marketplace-skills-category-all",
        "marketplace-skills-category-installed",
        "marketplace-skills-category-project",
        "marketplace-skills-category-personal",
        "marketplace-skills-sort",
        "marketplace-skills-filter",
        "marketplace-skills-install-file",
        "marketplace-skills-install-folder",
        "marketplace-skills-settings",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }

    // Search combines with collection filters and reports real counts.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.skills.query = "mysql".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(has_selector(visual, "marketplace-skill-card-library-mysql"));
    assert!(!has_selector(
        visual,
        "marketplace-skill-card-library-release-notes"
    ));
    assert!(has_selector(visual, "marketplace-skills-summary"));
    assert!(has_selector(visual, "marketplace-skills-clear-search"));
    click_selector(visual, "marketplace-skills-clear-search");
    harness
        .window
        .update(visual, |view, _, _| assert!(view.skills.query.is_empty()))
        .unwrap();
    assert!(has_selector(
        visual,
        "marketplace-skill-card-library-release-notes"
    ));

    click_selector_string(visual, "marketplace-skills-category-project");
    assert!(has_selector(visual, "marketplace-skill-card-file-review"));
    assert!(!has_selector(
        visual,
        "marketplace-skill-card-library-mysql"
    ));
    assert!(has_selector(visual, "marketplace-skills-summary"));
    click_selector_string(visual, "marketplace-skills-clear-filters-inline");
    assert!(has_selector(visual, "marketplace-skill-card-library-mysql"));

    click_selector(visual, "marketplace-skills-sort");
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.skills.sort, SkillSort::Name)
        })
        .unwrap();
    click_selector(visual, "marketplace-skills-sort");
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.skills.sort, SkillSort::Default)
        })
        .unwrap();

    // Card quick action flips the global enabled state and notifies the shell.
    click_selector_string(visual, "marketplace-skill-toggle-library-release-notes");
    {
        let events = harness.opened.lock().unwrap();
        assert!(
            events.iter().any(|event| matches!(
                event,
                MarketplaceEvent::SetSkillEnabled { path, enabled: false }
                    if path.contains("release-notes")
            )),
            "expected SetSkillEnabled(false), got {events:?}"
        );
    }
    harness
        .window
        .update(visual, |view, _, _| {
            let skill = view
                .skills
                .items
                .iter()
                .find(|skill| skill.id == "library-release-notes")
                .unwrap();
            assert!(!skill.enabled);
        })
        .unwrap();
    click_selector_string(visual, "marketplace-skill-toggle-library-release-notes");
    {
        let events = harness.opened.lock().unwrap();
        assert!(events.iter().any(|event| matches!(
            event,
            MarketplaceEvent::SetSkillEnabled { enabled: true, .. }
        )));
    }

    // Detail shows the rendered instructions and its primary action toggles too.
    click_selector_string(visual, "marketplace-skill-details-library-release-notes");
    for selector in [
        "marketplace-detail",
        "marketplace-detail-back",
        "marketplace-detail-title",
        "marketplace-detail-primary",
        "marketplace-skill-document-pane",
        "skill-document",
        "marketplace-skill-uninstall",
        "marketplace-skill-reveal",
        "marketplace-skill-settings",
        "marketplace-skill-details-meta",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(
                view.detail,
                Some(MarketplaceDetail::Skill("library-release-notes".into()))
            )
        })
        .unwrap();
    click_selector(visual, "marketplace-detail-primary");
    harness
        .window
        .update(visual, |view, _, _| {
            let skill = view
                .skills
                .items
                .iter()
                .find(|skill| skill.id == "library-release-notes")
                .unwrap();
            assert!(!skill.enabled);
        })
        .unwrap();
    click_selector_string(visual, "marketplace-skill-settings");
    assert!(
        harness
            .opened
            .lock()
            .unwrap()
            .contains(&MarketplaceEvent::OpenSettings(Section::Skills))
    );
    click_selector(visual, "marketplace-detail-back");
    assert!(!has_selector(visual, "marketplace-detail"));
    assert!(has_selector(
        visual,
        "marketplace-skill-card-library-release-notes"
    ));

    // A discovered file skill reads its Markdown on demand when opened.
    click_selector_string(visual, "marketplace-skill-details-file-review");
    settle(visual);
    assert!(has_selector(visual, "marketplace-skill-document-pane"));
    assert!(has_selector(visual, "skill-document"));
    assert!(!has_selector(visual, "marketplace-skill-uninstall"));
    click_selector(visual, "marketplace-detail-back");

    // Uninstall asks for confirmation, then removes the library entry.
    click_selector_string(visual, "marketplace-skill-details-library-mysql");
    click_selector(visual, "marketplace-skill-uninstall");
    assert!(has_selector(visual, "marketplace-skill-uninstall-confirm"));
    assert!(has_selector(visual, "marketplace-skill-uninstall-cancel"));
    click_selector(visual, "marketplace-skill-uninstall-cancel");
    assert!(!has_selector(visual, "marketplace-skill-uninstall-confirm"));
    click_selector(visual, "marketplace-skill-uninstall");
    click_selector(visual, "marketplace-skill-uninstall-confirm");
    settle(visual);
    assert!(
        native_code_core::skills::library::get(&library_root, "mysql")
            .unwrap()
            .is_none()
    );
    assert!(has_selector(visual, "marketplace-skills-notice"));
    assert!(!has_selector(
        visual,
        "marketplace-skill-card-library-mysql"
    ));
    assert!(has_selector(
        visual,
        "marketplace-skill-card-library-release-notes"
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn marketplace_skills_cover_loading_empty_error_and_install_preview(cx: &mut TestAppContext) {
    let dir = temp_dir("skill-import");
    let project = dir.join("project");
    let home = dir.join("home");
    let library_root = dir.join("data/skills-library");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let scope = SkillScope {
        project,
        home: Some(home),
        library_root: Some(library_root.clone()),
        disabled_paths: Vec::new(),
    };
    let harness = open(cx);
    harness
        .window
        .update(cx, |view, _, cx| {
            view.set_skill_scope(scope.clone(), cx);
            view.select_tab(MarketplaceTab::Skills, cx);
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    settle(visual);
    assert!(has_selector(visual, "marketplace-skills-empty"));
    assert!(has_selector(visual, "marketplace-skills-empty-install"));
    assert!(has_selector(visual, "marketplace-skills-open-settings"));

    harness
        .window
        .update(visual, |view, _, cx| {
            view.skills.loading = true;
            view.skills.loaded = false;
            view.skills.items.clear();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(has_selector(visual, "marketplace-skills-loading"));

    harness
        .window
        .update(visual, |view, _, cx| {
            view.skills.loading = false;
            view.skills.loaded = true;
            view.skills.error = Some("The skill library index is broken.".into());
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(has_selector(visual, "marketplace-skills-error"));
    assert!(has_selector(visual, "marketplace-skills-retry"));

    harness
        .window
        .update(visual, |view, _, cx| {
            view.skills.error = None;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();

    // Valid SKILL.md: preview → cancel leaves the library untouched.
    let source_dir = dir.join("incoming/new-skill");
    std::fs::create_dir_all(&source_dir).unwrap();
    let source = source_dir.join("SKILL.md");
    std::fs::write(
        &source,
        "---\nname: new-skill\ndescription: Helpful new skill\nversion: 1.0.0\ntags: [docs]\n---\n# New skill\n\nFollow the checklist.",
    )
    .unwrap();
    harness
        .window
        .update(visual, |view, _, cx| {
            view.inspect_skill_source(source.clone(), cx);
        })
        .unwrap();
    settle(visual);
    for selector in [
        "marketplace-skill-import",
        "marketplace-skill-import-source",
        "marketplace-skill-import-instructions",
        "marketplace-skill-import-apply",
        "marketplace-skill-import-cancel",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }
    assert!(
        native_code_core::skills::library::list(&library_root)
            .unwrap()
            .is_empty()
    );
    click_selector(visual, "marketplace-skill-import-cancel");
    assert!(!has_selector(visual, "marketplace-skill-import"));
    assert!(
        native_code_core::skills::library::list(&library_root)
            .unwrap()
            .is_empty()
    );

    // Apply actually installs and refreshes the catalog.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.inspect_skill_source(source.clone(), cx);
        })
        .unwrap();
    settle(visual);
    click_selector(visual, "marketplace-skill-import-apply");
    settle(visual);
    assert!(
        native_code_core::skills::library::get(&library_root, "new-skill")
            .unwrap()
            .is_some()
    );
    assert!(!has_selector(visual, "marketplace-skill-import"));
    assert!(has_selector(
        visual,
        "marketplace-skill-card-library-new-skill"
    ));

    // Invalid source shows a legible error with a way to dismiss it.
    let bad = dir.join("incoming/BAD.md");
    std::fs::write(
        &bad,
        "---\nname: Not Valid Name\ndescription: bad\n---\nBody",
    )
    .unwrap();
    harness
        .window
        .update(visual, |view, _, cx| {
            view.inspect_skill_source(bad.clone(), cx);
        })
        .unwrap();
    settle(visual);
    assert!(has_selector(visual, "marketplace-skill-import"));
    assert!(has_selector(visual, "marketplace-skill-import-error"));
    assert!(has_selector(visual, "marketplace-skill-import-cancel"));
    click_selector(visual, "marketplace-skill-import-cancel");
    assert!(!has_selector(visual, "marketplace-skill-import"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn marketplace_templates_filter_show_detail_and_use_template(cx: &mut TestAppContext) {
    let harness = open(cx);
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    click_selector(visual, "marketplace-tab-templates");
    for selector in [
        "marketplace-templates-card-find-critical-bugs",
        "marketplace-templates-card-scan-vulnerabilities",
        "marketplace-templates-card-triage-github-issues",
        "marketplace-templates-card-generate-docs",
        "marketplace-templates-card-repo-health",
        "marketplace-templates-sort",
        "marketplace-templates-open",
        "marketplace-templates-filter",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }

    // Category chip narrows to that category and See all returns to the catalog.
    click_selector_string(visual, "marketplace-templates-category-review");
    assert!(has_selector(visual, "marketplace-templates-section-review"));
    assert!(!has_selector(
        visual,
        "marketplace-templates-section-security"
    ));
    assert!(has_selector(visual, "marketplace-templates-summary"));
    assert!(has_selector(visual, "marketplace-templates-see-all-review"));
    click_selector_string(visual, "marketplace-templates-see-all-review");
    assert!(has_selector(
        visual,
        "marketplace-templates-section-security"
    ));

    // Search across name, trigger and prompt, then clear.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.template_query = "security".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(has_selector(visual, "marketplace-templates-section-search"));
    assert!(has_selector(
        visual,
        "marketplace-templates-card-scan-vulnerabilities"
    ));
    assert!(!has_selector(
        visual,
        "marketplace-templates-card-find-critical-bugs"
    ));
    click_selector(visual, "marketplace-templates-clear-search");
    harness
        .window
        .update(visual, |view, _, _| assert!(view.template_query.is_empty()))
        .unwrap();
    assert!(has_selector(
        visual,
        "marketplace-templates-card-find-critical-bugs"
    ));

    click_selector(visual, "marketplace-templates-sort");
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(
                view.template_sort,
                native_code_core::automations::templates::TemplateSort::Name
            )
        })
        .unwrap();
    click_selector(visual, "marketplace-templates-sort");

    // Empty state for a query with no matches.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.template_query = "zzz-no-template".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(has_selector(visual, "marketplace-templates-empty"));
    click_selector(visual, "marketplace-templates-clear-filters");
    assert!(has_selector(visual, "marketplace-templates-section-review"));

    // Card quick action emits the template id for the shell.
    click_selector_string(visual, "marketplace-templates-use-find-critical-bugs");
    {
        let events = harness.opened.lock().unwrap();
        assert!(
            events.iter().any(|event| event
                == &MarketplaceEvent::UseAutomationTemplate("find-critical-bugs".into())),
            "expected UseAutomationTemplate, got {events:?}"
        );
    }

    // Detail shows prompt + schedule and its primary action uses the template.
    click_selector_string(visual, "marketplace-templates-details-scan-vulnerabilities");
    for selector in [
        "marketplace-detail",
        "marketplace-detail-back",
        "marketplace-detail-title",
        "marketplace-detail-primary",
        "marketplace-template-prompt",
        "marketplace-template-schedule",
        "marketplace-template-open-automations",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(
                view.detail,
                Some(MarketplaceDetail::Template("scan-vulnerabilities".into()))
            )
        })
        .unwrap();
    let before = harness.opened.lock().unwrap().len();
    click_selector(visual, "marketplace-detail-primary");
    {
        let events = harness.opened.lock().unwrap();
        assert_eq!(events.len(), before + 1);
        assert_eq!(
            events.last(),
            Some(&MarketplaceEvent::UseAutomationTemplate(
                "scan-vulnerabilities".into()
            ))
        );
    }
    click_selector_string(visual, "marketplace-template-open-automations");
    assert!(harness.opened.lock().unwrap().last() == Some(&MarketplaceEvent::OpenAutomations));
    click_selector(visual, "marketplace-detail-back");
    assert!(!has_selector(visual, "marketplace-detail"));
    assert!(has_selector(
        visual,
        "marketplace-templates-card-scan-vulnerabilities"
    ));
}

#[gpui::test]
fn marketplace_apps_sort_detail_navigation_and_connected_controls(cx: &mut TestAppContext) {
    let harness = open(cx);
    let mut snapshot = native_code_core::connectors::ConnectorsService::default_snapshot();
    for app in &mut snapshot.apps {
        if app.id == "bitbucket" {
            app.connected = true;
            app.composio_connected = true;
            app.effective_backend = Some(Backend::Composio);
            app.composio_account = Some("Work".into());
            app.composio_account_id = Some("ca_bitbucket".into());
            app.composio_accounts = vec![native_code_core::connectors::AccountView {
                id: "ca_bitbucket".into(),
                label: "Work".into(),
                alias: Some("Work".into()),
                display_name: None,
                status: "ACTIVE".into(),
                active: true,
                disabled: false,
            }];
        }
    }
    harness
        .window
        .update(cx, |view, _, cx| {
            view.connectors.snapshot = Some(std::sync::Arc::new(snapshot));
            view.connectors.loaded = true;
            view.connectors.loading = false;
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.run_until_parked();
    assert!(visual.debug_bounds("marketplace-connectors-sort").is_some());

    // Sort cycles Curated → A–Z → Connected first → Curated.
    click_selector(visual, "marketplace-connectors-sort");
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.app_sort, AppSort::Name)
        })
        .unwrap();
    let github = visual
        .debug_bounds("marketplace-connectors-app-github")
        .unwrap();
    let bitbucket = visual
        .debug_bounds("marketplace-connectors-app-bitbucket")
        .unwrap();
    assert!(
        bitbucket.left() < github.left() || bitbucket.top() < github.top() - px(1.),
        "A–Z puts Bitbucket before GitHub: {bitbucket:?} vs {github:?}"
    );
    click_selector(visual, "marketplace-connectors-sort");
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.app_sort, AppSort::Connected)
        })
        .unwrap();
    let github = visual
        .debug_bounds("marketplace-connectors-app-github")
        .unwrap();
    let bitbucket = visual
        .debug_bounds("marketplace-connectors-app-bitbucket")
        .unwrap();
    assert!(
        bitbucket.left() < github.left() || bitbucket.top() < github.top() - px(1.),
        "Connected first puts Bitbucket before GitHub: {bitbucket:?} vs {github:?}"
    );
    click_selector(visual, "marketplace-connectors-sort");
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.app_sort, AppSort::Curated)
        })
        .unwrap();

    // Detail page for an app with direct MCP and related apps.
    click_selector(visual, "marketplace-connectors-details-github");
    for selector in [
        "marketplace-detail",
        "marketplace-detail-back",
        "marketplace-detail-title",
        "marketplace-detail-primary",
        "marketplace-detail-mcp",
        "marketplace-detail-connection",
        "marketplace-detail-about",
        "marketplace-detail-how",
        "marketplace-detail-related",
        "marketplace-detail-related-bitbucket",
        "marketplace-connectors-backend-github-auto",
        "marketplace-connectors-backend-github-direct",
        "marketplace-connectors-backend-github-composio",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }
    assert!(!has_selector(visual, "marketplace-connectors-app-github"));
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(view.detail, Some(MarketplaceDetail::App("github".into())));
        })
        .unwrap();
    click_selector_string(visual, "marketplace-detail-related-bitbucket");
    harness
        .window
        .update(visual, |view, _, _| {
            assert_eq!(
                view.detail,
                Some(MarketplaceDetail::App("bitbucket".into()))
            );
        })
        .unwrap();
    assert!(!has_selector(
        visual,
        "marketplace-connectors-backend-bitbucket-auto"
    ));
    click_selector(visual, "marketplace-detail-mcp");
    assert!(
        harness
            .opened
            .lock()
            .unwrap()
            .contains(&MarketplaceEvent::OpenSettings(Section::Mcp))
    );
    click_selector(visual, "marketplace-detail-back");
    assert!(has_selector(visual, "marketplace-connectors-app-github"));

    // Connected Composio app detail shows account controls and disconnect.
    click_selector(visual, "marketplace-connectors-details-bitbucket");
    for selector in [
        "marketplace-detail-disconnect",
        "marketplace-detail-account-bitbucket-ca_bitbucket",
        "marketplace-detail-account-active-bitbucket-ca_bitbucket",
        "marketplace-detail-alias-bitbucket",
        "marketplace-detail-connect-another-row",
    ] {
        assert!(has_selector(visual, selector), "missing {selector}");
    }

    // Card error is visible in the detail view too.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.detail = Some(MarketplaceDetail::App("github".into()));
            view.connectors.card_error = Some(("github".into(), "Composio timed out.".into()));
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(has_selector(visual, "marketplace-detail-error"));
}

#[gpui::test]
fn marketplace_responsive_layout_and_themes_stay_within_bounds(cx: &mut TestAppContext) {
    let harness = open(cx);
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    click_selector(visual, "marketplace-tab-templates");

    // Narrow phone-ish window: one column, no element wider than the window.
    visual.simulate_resize(size(px(520.), px(1600.)));
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
    }
    let window_width = visual.debug_bounds("marketplace").unwrap().right();
    assert!(window_width <= px(520.001));
    let first = visual
        .debug_bounds("marketplace-templates-card-find-critical-bugs")
        .unwrap();
    let second = visual
        .debug_bounds("marketplace-templates-card-add-test-coverage")
        .unwrap();
    assert!(first.right() <= window_width);
    assert!(second.right() <= window_width);
    assert_eq!(first.left(), second.left());
    assert!(second.top() >= first.bottom() - px(1.));
    let templates_tab = visual.debug_bounds("marketplace-tab-templates").unwrap();
    assert!(templates_tab.right() <= window_width);

    // Detail view fits too.
    click_selector_string(visual, "marketplace-templates-details-find-critical-bugs");
    let detail = visual.debug_bounds("marketplace-detail").unwrap();
    assert!(detail.right() <= window_width + px(1.));
    assert!(detail.left() >= px(-1.));
    let title = visual.debug_bounds("marketplace-detail-title").unwrap();
    assert!(title.right() <= window_width + px(1.));
    let primary = visual.debug_bounds("marketplace-detail-primary").unwrap();
    assert!(primary.left() >= detail.left() - px(1.));
    assert!(primary.right() <= detail.right() + px(1.));
    click_selector(visual, "marketplace-detail-back");

    // Medium width switches to two columns; wide to three.
    visual.simulate_resize(size(px(900.), px(1600.)));
    visual.run_until_parked();
    for _ in 0..2 {
        visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
    }
    let first = visual
        .debug_bounds("marketplace-templates-card-find-critical-bugs")
        .unwrap();
    let second = visual
        .debug_bounds("marketplace-templates-card-add-test-coverage")
        .unwrap();
    assert_eq!(first.top(), second.top());
    assert!(second.left() > first.left());

    // Light and dark themes paint the same layout without overflow.
    let _restore = crate::theme::configure_for_test();
    for light in [true, false] {
        let prefs = crate::settings::Preferences {
            theme: if light { "light".into() } else { "dark".into() },
            ..Default::default()
        };
        crate::theme::configure(&prefs, light);
        harness
            .window
            .update(visual, |_, _, cx| cx.notify())
            .unwrap();
        visual.run_until_parked();
        let width = visual.debug_bounds("marketplace").unwrap().right();
        assert!(width <= px(900.001));
        let first = visual
            .debug_bounds("marketplace-templates-card-find-critical-bugs")
            .unwrap();
        assert!(first.right() <= width);
    }
}

#[gpui::test]
fn marketplace_virtualizes_long_result_lists_and_renders_more_on_scroll(cx: &mut TestAppContext) {
    let harness = open(cx);
    let mut snapshot = ConnectorsService::default_snapshot();
    let base = snapshot.apps[0].clone();
    for ix in 0..80 {
        snapshot.apps.push(remote_app(
            &base,
            &format!("remote_virtual_{ix:02}"),
            &format!("Remote Virtual {ix:02}"),
            "Syncs calendars and engineering workflows across tools.",
            "developer",
            "Developer",
            "RV",
        ));
    }
    harness
        .window
        .update(cx, |view, _, cx| {
            view.connectors.snapshot = Some(Arc::new(snapshot));
            view.connectors.loaded = true;
            view.connectors.loading = false;
            view.connectors.query = "remote virtual".into();
            view.connectors.category = "all".into();
            view.app_sort = AppSort::Curated;
            cx.notify();
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.simulate_resize(size(px(1200.), px(760.)));
    visual.run_until_parked();
    settle(visual);
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-remote_virtual_00")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-connectors-app-remote_virtual_59")
            .is_none()
    );

    harness
        .window
        .update(visual, |view, _, cx| {
            view.cards_built = 0;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    let built = harness
        .window
        .update(visual, |view, _, _| view.cards_built)
        .unwrap();
    assert!(built > 0, "visible cards must be built");
    assert!(
        built <= 30,
        "only rows near the viewport should build, built {built} of 60 cards"
    );

    // Scrolling inside the list renders only the newly visible window.
    harness
        .window
        .update(visual, |view, _, cx| {
            view.cards_built = 0;
            view.list.scroll_by(px(900.));
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    let (scrolled, top) = harness
        .window
        .update(visual, |view, _, _| {
            (view.cards_built, view.list.logical_scroll_top().item_ix)
        })
        .unwrap();
    assert!(top > 0, "the list must move when scrolled");
    assert!(
        scrolled > 0 && scrolled <= 30,
        "built {scrolled} after scroll"
    );
}

#[gpui::test]
fn marketplace_virtualizes_long_skill_collections(cx: &mut TestAppContext) {
    let harness = open(cx);
    let items: Vec<native_code_core::skills::catalog::CatalogSkill> = (0..130)
        .map(|ix| test_catalog_skill(ix, "personal"))
        .collect();
    harness
        .window
        .update(cx, |view, _, cx| {
            view.skills.items = items;
            view.skills.loaded = true;
            view.skills.loading = false;
            view.skills.revision = view.skills.revision.wrapping_add(1);
            view.skills.query.clear();
            view.skills.category = "all".into();
            view.skills.sort = SkillSort::Default;
            view.skills_page = SEARCH_RESULT_LIMIT;
            view.select_tab(MarketplaceTab::Skills, cx);
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    visual.simulate_resize(size(px(1200.), px(760.)));
    visual.run_until_parked();
    settle(visual);
    assert!(
        visual
            .debug_bounds("marketplace-skill-card-library-skill-000")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("marketplace-skill-card-library-skill-059")
            .is_none()
    );
    harness
        .window
        .update(visual, |view, _, cx| {
            view.cards_built = 0;
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    let built = harness
        .window
        .update(visual, |view, _, _| view.cards_built)
        .unwrap();
    assert!(built > 0, "visible skill cards must be built");
    assert!(
        built <= 30,
        "only rows near the viewport should build, built {built} of 60 skill cards"
    );
}

fn test_catalog_skill(
    index: usize,
    collection: &str,
) -> native_code_core::skills::catalog::CatalogSkill {
    native_code_core::skills::catalog::CatalogSkill {
        id: format!("library-skill-{index:03}"),
        name: format!("Skill {index:03}"),
        description: format!("Skill number {index} for the catalog"),
        version: Some("1.0.0".into()),
        tags: vec!["catalog".into()],
        author: Some("Native Code".into()),
        source: Some("local".into()),
        provider: "library".into(),
        scope: "library".into(),
        collection: collection.into(),
        path: format!("/skills/skill-{index}/SKILL.md"),
        enabled: true,
        installed_at: Some(1),
        updated_at: Some(1),
        instructions: None,
        resources: Vec::new(),
    }
}

#[gpui::test]
fn marketplace_derived_caches_rebuild_only_when_inputs_change(cx: &mut TestAppContext) {
    let harness = open(cx);
    let mut snapshot = ConnectorsService::default_snapshot();
    let base = snapshot.apps[0].clone();
    for ix in 0..180 {
        let category = if ix % 2 == 0 {
            "developer"
        } else {
            "productivity"
        };
        let label = if category == "developer" {
            "Developer"
        } else {
            "Productivity"
        };
        snapshot.apps.push(remote_app(
            &base,
            &format!("remote_{ix:03}"),
            &format!("Remote Toolkit {ix:03}"),
            "Syncs calendars and engineering workflows across tools.",
            category,
            label,
            "RT",
        ));
    }
    let snapshot = Arc::new(snapshot);
    let before = harness
        .window
        .update(cx, |view, _, _| {
            view.connectors.snapshot = Some(snapshot.clone());
            view.connectors.loaded = true;
            view.connectors.loading = false;
            view.connectors.query.clear();
            view.connectors.category = "all".into();
            view.app_sort = AppSort::Curated;
            view.apps_builds
        })
        .unwrap();
    harness
        .window
        .update(cx, |view, _, _| {
            let first = view.apps_derived(&snapshot);
            assert_eq!(view.apps_builds, before + 1);
            let second = view.apps_derived(&snapshot);
            assert!(std::rc::Rc::ptr_eq(&first, &second));
            assert_eq!(view.apps_builds, before + 1);

            // The cached derivation must match the reference pipeline for every input.
            for (query, category, sort) in [
                ("", "all", AppSort::Curated),
                ("", "developer", AppSort::Name),
                ("remote 1", "all", AppSort::Curated),
                ("calendar", "productivity", AppSort::Connected),
                ("remote", "all", AppSort::Name),
            ] {
                view.connectors.query = query.into();
                view.connectors.category = category.into();
                view.app_sort = sort;
                let derived = view.apps_derived(&snapshot);
                let normalized_category = normalize_category(category);
                let expected_counts = {
                    let scope: Vec<&AppView> = if query.trim().is_empty() {
                        snapshot.apps.iter().filter(|app| app.featured).collect()
                    } else {
                        filter_catalog(&snapshot.apps, query, "all")
                    };
                    category_counts(&scope)
                };
                assert_eq!(derived.counts, expected_counts, "{query}/{category}");
                let mut expected_filtered =
                    filter_catalog(&snapshot.apps, query, normalized_category.as_str());
                sort_apps(&mut expected_filtered, sort);
                let expected_sections = if !query.trim().is_empty() {
                    if expected_filtered.is_empty() {
                        Vec::new()
                    } else {
                        let apps: Vec<AppView> = expected_filtered
                            .iter()
                            .take(SEARCH_RESULT_LIMIT)
                            .map(|app| (*app).clone())
                            .collect();
                        let total = apps.len();
                        vec![CatalogSection {
                            id: "search".into(),
                            label: "Results".into(),
                            total,
                            apps,
                        }]
                    }
                } else {
                    group_sections_refs(
                        &expected_filtered,
                        (normalized_category == "all").then_some(SECTION_PREVIEW_LIMIT),
                    )
                };
                assert_eq!(derived.sections, expected_sections, "{query}/{category}");
            }

            // Same inputs (even with different whitespace/case) reuse the cache.
            view.connectors.query = "  REMOTE  ".into();
            view.connectors.category = "all".into();
            view.app_sort = AppSort::Name;
            let cached = view.apps_derived(&snapshot);
            let builds = view.apps_builds;
            let again = view.apps_derived(&snapshot);
            assert!(std::rc::Rc::ptr_eq(&cached, &again));
            assert_eq!(view.apps_builds, builds);

            // Each input invalidates exactly once.
            view.connectors.query = "remote 12".into();
            let changed = view.apps_derived(&snapshot);
            assert_eq!(view.apps_builds, builds + 1);
            assert!(!std::rc::Rc::ptr_eq(&cached, &changed));
            view.apps_derived(&snapshot);
            assert_eq!(view.apps_builds, builds + 1);

            view.connectors.category = "developer".into();
            view.apps_derived(&snapshot);
            assert_eq!(view.apps_builds, builds + 2);
            view.app_sort = AppSort::Connected;
            view.apps_derived(&snapshot);
            assert_eq!(view.apps_builds, builds + 3);
            let refreshed = Arc::new((*snapshot).clone());
            view.apps_derived(&refreshed);
            assert_eq!(view.apps_builds, builds + 4);

            // Leave the cache warm for the current inputs, then notify to render.
            view.connectors.query = "remote 1".into();
            view.connectors.category = "all".into();
            view.app_sort = AppSort::Curated;
            view.apps_derived(&snapshot);
            view.connectors.snapshot = Some(snapshot.clone());
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    let builds = harness
        .window
        .update(visual, |view, _, cx| {
            cx.notify();
            view.apps_builds
        })
        .unwrap();
    visual.run_until_parked();
    for _ in 0..3 {
        harness
            .window
            .update(visual, |_, _, cx| cx.notify())
            .unwrap();
        visual.run_until_parked();
    }
    assert_eq!(
        harness
            .window
            .update(visual, |view, _, _| view.apps_builds)
            .unwrap(),
        builds,
        "renders with unchanged inputs must reuse the Apps derivation"
    );
    harness
        .window
        .update(visual, |view, _, cx| {
            view.connectors.query = "calendar".into();
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert_eq!(
        harness
            .window
            .update(visual, |view, _, _| view.apps_builds)
            .unwrap(),
        builds + 1,
        "a query change rebuilds once on the next render"
    );
}

#[gpui::test]
fn marketplace_skill_and_template_caches_and_idle_refresh(cx: &mut TestAppContext) {
    let harness = open(cx);
    let items: Vec<native_code_core::skills::catalog::CatalogSkill> = (0..130)
        .map(|ix| {
            let collection = if ix % 3 == 0 { "installed" } else { "personal" };
            test_catalog_skill(ix, collection)
        })
        .collect();
    harness
        .window
        .update(cx, |view, _, cx| {
            view.skills.items = items;
            view.skills.loaded = true;
            view.skills.loading = false;
            view.skills.revision = view.skills.revision.wrapping_add(1);
            view.skills.query.clear();
            view.skills.category = "all".into();
            view.skills.sort = SkillSort::Default;
            view.skills_page = SEARCH_RESULT_LIMIT;

            let first = view.skills_derived();
            let builds = view.skills_builds;
            let again = view.skills_derived();
            assert!(std::rc::Rc::ptr_eq(&first, &again));
            assert_eq!(view.skills_builds, builds);
            assert_eq!(first.total, 130);
            assert_eq!(first.installed, 44);

            view.skills.query = "skill 01".into();
            let searched = view.skills_derived();
            assert_eq!(view.skills_builds, builds + 1);
            assert!(searched.sections.len() == 1);
            assert!(searched.sections[0].skills.len() <= SEARCH_RESULT_LIMIT);
            view.skills_derived();
            assert_eq!(view.skills_builds, builds + 1);
            view.skills.category = "personal".into();
            let personal = view.skills_derived();
            assert_eq!(view.skills_builds, builds + 2);
            assert!(personal.sections.len() <= 1);
            view.skills.sort = SkillSort::Name;
            view.skills_derived();
            assert_eq!(view.skills_builds, builds + 3);
            view.skills.revision = view.skills.revision.wrapping_add(1);
            view.skills_derived();
            assert_eq!(view.skills_builds, builds + 4);

            // Long collection lists are paged and expose how many remain.
            view.skills.query.clear();
            view.skills.category = "personal".into();
            view.skills.sort = SkillSort::Default;
            view.skills_page = SEARCH_RESULT_LIMIT;
            let paged = view.skills_derived();
            assert_eq!(paged.filtered_count, 86);
            assert_eq!(paged.visible_filtered_count, SEARCH_RESULT_LIMIT);
            assert_eq!(paged.remaining, 86 - SEARCH_RESULT_LIMIT);
            assert_eq!(paged.sections[0].skills.len(), SEARCH_RESULT_LIMIT);
            view.skills_page = SEARCH_RESULT_LIMIT * 2;
            let all = view.skills_derived();
            assert_eq!(all.remaining, 0);
            assert_eq!(all.sections[0].skills.len(), 86);
            view.skills_page = SEARCH_RESULT_LIMIT;

            // Templates derive once per input and invalidate on each change.
            let templates = view.templates_derived();
            let tbuilds = view.templates_builds;
            let templates_again = view.templates_derived();
            assert!(std::rc::Rc::ptr_eq(&templates, &templates_again));
            assert_eq!(view.templates_builds, tbuilds);
            view.template_query = "review".into();
            view.templates_derived();
            assert_eq!(view.templates_builds, tbuilds + 1);
            view.template_category = "security".into();
            view.templates_derived();
            assert_eq!(view.templates_builds, tbuilds + 2);
            view.template_sort = TemplateSort::Name;
            view.templates_derived();
            assert_eq!(view.templates_builds, tbuilds + 3);
            view.templates_derived();
            assert_eq!(view.templates_builds, tbuilds + 3);

            // Refreshing with loaded data and the same context starts no work.
            view.connectors.loaded = true;
            view.connectors.loading = false;
            view.skills.loaded = true;
            view.skills.loading = false;
            let connectors_generation = view.connectors.generation;
            let skills_generation = view.skills.generation;
            view.refresh(cx);
            assert_eq!(view.connectors.generation, connectors_generation);
            assert_eq!(view.skills.generation, skills_generation);
            assert!(!view.connectors.loading);
            assert!(!view.skills.loading);
        })
        .unwrap();
}

#[gpui::test]
fn marketplace_skills_long_collection_pages_with_show_more(cx: &mut TestAppContext) {
    let harness = open(cx);
    let items: Vec<native_code_core::skills::catalog::CatalogSkill> = (0..70)
        .map(|ix| test_catalog_skill(ix, "personal"))
        .collect();
    harness
        .window
        .update(cx, |view, _, cx| {
            view.skills.items = items;
            view.skills.loaded = true;
            view.skills.loading = false;
            view.skills.revision = view.skills.revision.wrapping_add(1);
            view.skills.query.clear();
            view.skills.category = "all".into();
            view.skills.sort = SkillSort::Default;
            view.skills_page = SEARCH_RESULT_LIMIT;
            view.select_tab(MarketplaceTab::Skills, cx);
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(harness.window.into(), cx);
    // A tall viewport keeps the "Show more" button reachable by a real click.
    visual.simulate_resize(size(px(1200.), px(7000.)));
    visual.run_until_parked();
    settle(visual);
    click_selector(visual, "marketplace-skills-category-personal");
    assert!(has_selector(
        visual,
        "marketplace-skill-card-library-skill-000"
    ));
    assert!(!has_selector(
        visual,
        "marketplace-skill-card-library-skill-069"
    ));
    assert!(has_selector(visual, "marketplace-skills-show-more"));
    click_selector(visual, "marketplace-skills-show-more");
    assert!(has_selector(
        visual,
        "marketplace-skill-card-library-skill-069"
    ));
    assert!(!has_selector(visual, "marketplace-skills-show-more"));
    assert!(has_selector(visual, "marketplace-skills-summary"));
}
