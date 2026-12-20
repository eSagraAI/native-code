//! Surface tests for the Focused layout's icon rail and the secondary
//! column's header: the real destinations as icons, the All / Unread tabs
//! with their counter, and the filter field that narrows Bots and threads.
use super::*;
use crate::shell::tests::window;
use gpui::{TestAppContext, VisualTestContext};

fn bind(cx: &mut TestAppContext) {
    cx.update(|cx| {
        crate::shell::bind_keys(cx);
        crate::input::bind(cx);
        crate::popover::bind(cx);
    });
}

/// `debug_bounds` wants a static selector; dynamic ones are leaked like the
/// other sidebar tests do.
fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// Adds a named Bot to the roster the way the section's New bot action does.
fn add_bot(shell: &mut Shell, name: &str, cx: &mut Context<Shell>) -> String {
    let id = shell
        .monos
        .as_ref()
        .map(|monos| {
            monos.update(cx, |monos, cx| {
                let id = monos.roster.create(vec![]).id.clone();
                if let Some(mono) = monos.roster.get_mut(&id) {
                    mono.name = name.into();
                }
                cx.notify();
                id
            })
        })
        .expect("the Monos manager is always created");
    shell.invalidate_chrome(cx);
    id
}

#[gpui::test]
fn icon_rail_shows_real_destinations_only_in_the_focused_layout(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    for selector in [
        "icon-rail",
        "icon-rail-brand",
        "icon-rail-bots",
        "icon-rail-search",
        "icon-rail-inbox",
        "icon-rail-email",
        "icon-rail-todos",
        "icon-rail-artifacts",
        "icon-rail-automations",
        "icon-rail-marketplace",
    ] {
        assert!(
            visual.debug_bounds(selector).is_some(),
            "missing {selector}"
        );
    }
    // The rail is the narrow strip left of the secondary column.
    let rail = visual.debug_bounds("icon-rail").unwrap();
    assert_eq!(rail.size.width, px(super::icon_rail::ICON_RAIL_WIDTH));
    let column = visual.debug_bounds("sidebar-frame").unwrap();
    assert!(rail.right() <= column.left());
    // The classic layout keeps its original project rail instead.
    window
        .update(visual, |shell, _, cx| {
            shell.workspace.classic_layout = true;
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("icon-rail").is_none());
    assert!(visual.debug_bounds("project-rail").is_some());
    // The boxy Focused frame keeps the rail too.
    window
        .update(visual, |shell, _, cx| {
            shell.workspace.classic_layout = false;
            shell.workspace.new_layout_boxy = true;
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("icon-rail").is_some());
    // Settings has a single entry: the secondary column's footer row.
    assert!(visual.debug_bounds("icon-rail-settings").is_none());
    assert!(visual.debug_bounds("sidebar-settings").is_some());
}

#[gpui::test]
fn marketplace_lives_in_the_icon_rail_and_the_classic_sidebar(cx: &mut TestAppContext) {
    use crate::workspace::{AppView, TitleTab};
    bind(cx);
    let (window, _, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let rail = visual.debug_bounds("icon-rail-marketplace").unwrap();
    visual.simulate_click(rail.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    window
        .read_with(visual, |shell, cx| {
            assert_eq!(shell.active_app_view, Some(AppView::Marketplace));
            assert_eq!(shell.app_view_label(), Some("Marketplace"));
            assert!(shell.marketplace.is_some());
            assert!(
                shell
                    .workspace
                    .title_order
                    .contains(&TitleTab::App(AppView::Marketplace))
            );
            assert!(shell.marketplace.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.connectors.loaded
                    || view.connectors.loading
                    || view.connectors.snapshot.is_some()
            }));
        })
        .unwrap();
    assert!(visual.debug_bounds("marketplace").is_some());
    // The same rail icon closes it; the keyboard shortcut opens it again.
    let rail = visual.debug_bounds("icon-rail-marketplace").unwrap();
    visual.simulate_click(rail.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| assert_eq!(shell.active_app_view, None))
        .unwrap();
    visual.dispatch_action(OpenMarketplace);
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert_eq!(shell.active_app_view, Some(AppView::Marketplace))
        })
        .unwrap();
    // Classic layout: expanded sidebar navigation lists Marketplace.
    window
        .update(visual, |shell, window, cx| {
            shell.close_app_view(window, cx);
            shell.workspace.classic_layout = true;
            shell.workspace.project_rail_open = true;
            shell.layout_changed(cx);
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    let entry = visual
        .debug_bounds("sidebar-navigation-Marketplace")
        .unwrap();
    visual.simulate_click(entry.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert_eq!(shell.active_app_view, Some(AppView::Marketplace))
        })
        .unwrap();
    // Collapsed (compact) project rail keeps the Marketplace icon reachable.
    window
        .update(visual, |shell, window, cx| {
            shell.close_app_view(window, cx);
            shell.workspace.project_rail_open = false;
            shell.layout_changed(cx);
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    let compact = visual.debug_bounds("rail-view-marketplace").unwrap();
    visual.simulate_click(compact.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert_eq!(shell.active_app_view, Some(AppView::Marketplace))
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("marketplace").is_some());
}

#[gpui::test]
fn settings_connector_capability_opens_marketplace(cx: &mut TestAppContext) {
    use crate::workspace::AppView;
    bind(cx);
    let (window, _, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    window
        .update(visual, |shell, window, cx| {
            shell.open_settings(crate::settings::Section::ComputerUse, window, cx)
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    let open = visual.debug_bounds("settings-open-marketplace").unwrap();
    visual.simulate_click(open.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert!(
                shell.settings.is_none(),
                "Settings gives way to Marketplace"
            );
            assert_eq!(shell.active_app_view, Some(AppView::Marketplace));
        })
        .unwrap();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("marketplace").is_some());
}

#[gpui::test]
fn icon_rail_destinations_open_and_close_their_views(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    // Inbox opens from its icon; the same icon closes it again.
    let inbox = visual.debug_bounds("icon-rail-inbox").unwrap();
    visual.simulate_click(inbox.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert_eq!(shell.app_view_label(), Some("Inbox"));
        })
        .unwrap();
    let inbox = visual.debug_bounds("icon-rail-inbox").unwrap();
    visual.simulate_click(inbox.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| assert_eq!(shell.app_view_label(), None))
        .unwrap();
    // Search toggles the global search the same way.
    let search = visual.debug_bounds("icon-rail-search").unwrap();
    visual.simulate_click(search.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| assert!(shell.app_search.is_some()))
        .unwrap();
    let search = visual.debug_bounds("icon-rail-search").unwrap();
    visual.simulate_click(search.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| assert!(shell.app_search.is_none()))
        .unwrap();
}

/// Lets a sidebar slide settle: backdate its start past the spring's finish
/// and draw the frame that samples it, like the pane motion tests do.
fn settle_slide(window: gpui::WindowHandle<Shell>, visual: &mut VisualTestContext) {
    window
        .update(visual, |shell, _, cx| {
            if let Some(slide) = shell.sidebar_slide.as_ref() {
                slide.elapsed(std::time::Duration::from_secs(1));
            }
            cx.notify();
        })
        .unwrap();
    visual
        .update_window(window.into(), |_, w, cx| {
            w.simulate_next_frame(cx);
            w.draw(cx).clear(cx);
        })
        .unwrap();
    visual.run_until_parked();
}

#[gpui::test]
fn icon_rail_bots_button_toggles_the_secondary_column(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("sidebar-content").is_some());
    let bots = visual.debug_bounds("icon-rail-bots").unwrap();
    visual.simulate_click(bots.center(), Default::default());
    visual.run_until_parked();
    settle_slide(window, visual);
    window
        .read_with(visual, |shell, _| assert!(!shell.workspace.sidebar_visible))
        .unwrap();
    assert!(visual.debug_bounds("sidebar-content").is_none());
    // The rail itself stays put while the column is away.
    assert!(visual.debug_bounds("icon-rail").is_some());
    let bots = visual.debug_bounds("icon-rail-bots").unwrap();
    visual.simulate_click(bots.center(), Default::default());
    visual.run_until_parked();
    settle_slide(window, visual);
    window
        .read_with(visual, |shell, _| assert!(shell.workspace.sidebar_visible))
        .unwrap();
    assert!(visual.debug_bounds("sidebar-content").is_some());
}

#[gpui::test]
fn unread_tab_counts_filters_and_persists(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let row_a = selector(format!("sidebar-session-{a}"));
    let row_b = selector(format!("sidebar-session-{b}"));
    assert!(visual.debug_bounds(row_a).is_some());
    assert!(visual.debug_bounds(row_b).is_some());
    // Nothing unread yet: no badge.
    assert!(visual.debug_bounds("sidebar-unread-count").is_none());
    // A background turn finishes unseen, as refresh_session_mark records.
    window
        .update(visual, |shell, _, cx| {
            shell.unseen_finished.insert(a);
            shell.notify_sidebar(cx);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("sidebar-unread-count").is_some());
    // The Unread tab narrows the list to that thread; the read project's
    // group hides entirely.
    let tab = visual.debug_bounds("sidebar-tab-unread").unwrap();
    visual.simulate_click(tab.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert!(shell.workspace.sidebar_unread_only)
        })
        .unwrap();
    assert!(visual.debug_bounds(row_a).is_some());
    assert!(visual.debug_bounds(row_b).is_none());
    assert!(
        visual
            .debug_bounds("sidebar-project-group-/work/native-code")
            .is_none()
    );
    // Keyboard stepping follows the filtered list.
    window
        .read_with(visual, |shell, cx| {
            let ids = shell.sidebar_navigation_ids(cx);
            assert!(ids.contains(&a));
            assert!(!ids.contains(&b));
        })
        .unwrap();
    // The choice survives a restart.
    window
        .read_with(visual, |shell, _| {
            let saved = shell.latest_state.lock().unwrap().clone();
            let restored = Workspace::restore(Some(&saved), &[], "/work/native-code");
            assert!(restored.sidebar_unread_only);
        })
        .unwrap();
    // All brings every thread back.
    let all = visual.debug_bounds("sidebar-tab-all").unwrap();
    visual.simulate_click(all.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds(row_a).is_some());
    assert!(visual.debug_bounds(row_b).is_some());
}

#[gpui::test]
fn column_search_field_filters_threads_and_bots(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    let bot = window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.sessions[&b].update(cx, |session, _| {
                session.summary.title = "Quarterly planning notes".into();
            });
            let bot = add_bot(shell, "Release shepherd", cx);
            shell.invalidate_chrome(cx);
            bot
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let row_a = selector(format!("sidebar-session-{a}"));
    let row_b = selector(format!("sidebar-session-{b}"));
    let bot_row = selector(format!("mono-rail-{bot}"));
    assert!(visual.debug_bounds(row_a).is_some());
    assert!(visual.debug_bounds(row_b).is_some());
    assert!(visual.debug_bounds(bot_row).is_some());
    // Typing in the column's field narrows threads and Bots by title/name.
    window
        .update(visual, |shell, _, cx| {
            shell.classic_session_search.update(cx, |input, cx| {
                input.set_text("planning".into(), cx);
            });
        })
        .unwrap();
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| assert_eq!(shell.query, "planning"))
        .unwrap();
    assert!(visual.debug_bounds(row_a).is_none());
    assert!(visual.debug_bounds(row_b).is_some());
    assert!(visual.debug_bounds(bot_row).is_none());
    // A Bot's name matches too.
    window
        .update(visual, |shell, _, cx| {
            shell.classic_session_search.update(cx, |input, cx| {
                input.set_text("shepherd".into(), cx);
            });
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds(row_b).is_none());
    assert!(visual.debug_bounds(bot_row).is_some());
    // Clearing restores everything.
    window
        .update(visual, |shell, _, cx| {
            shell.classic_session_search.update(cx, |input, cx| {
                input.set_text(String::new(), cx);
            });
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds(row_a).is_some());
    assert!(visual.debug_bounds(row_b).is_some());
    assert!(visual.debug_bounds(bot_row).is_some());
}
