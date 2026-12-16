use super::tests::window;
use crate::right_panel::RightTab;
use gpui::TestAppContext;

fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
}

#[gpui::test]
fn focused_sidebar_opens_on_the_hub_and_returns_from_terminal(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, _, _) = window(cx);
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    window
        .update(visual, |shell, window, cx| {
            shell.workspace.preferences.set_terminal_placement("panel");
            shell.apply_preferences(cx);
            shell.toggle_right_panel(window, cx);
        })
        .unwrap();
    visual.run_until_parked();

    assert!(visual.debug_bounds("hub-view").is_some());
    assert!(visual.debug_bounds("right-panel-hub").is_some());
    assert!(visual.debug_bounds("explorer-header").is_none());
    assert!(visual.debug_bounds("changes-header").is_none());
    assert!(visual.debug_bounds("history-toolbar").is_none());
    // Files, changes, history, threads and agent settings live in the top
    // buttons/sidebar already; the workspace hub only keeps browser and
    // terminal.
    assert!(visual.debug_bounds("hub-tool-browser").is_some());
    assert!(visual.debug_bounds("hub-tool-terminal").is_some());
    assert!(visual.debug_bounds("hub-tool-files").is_none());
    assert!(visual.debug_bounds("hub-tool-changes").is_none());
    assert!(visual.debug_bounds("hub-tool-history").is_none());
    assert!(visual.debug_bounds("hub-tool-threads").is_none());
    assert!(visual.debug_bounds("hub-tool-agent-settings").is_none());

    click(visual, "hub-tool-terminal");
    assert!(visual.debug_bounds("panel-terminal").is_some());
    assert!(visual.debug_bounds("hub-view").is_none());
    window
        .update(visual, |shell, _, cx| {
            let panel = shell.right_panel.as_ref().unwrap().read(cx);
            assert_eq!(panel.tab(), RightTab::Terminal);
            assert!(!panel.hub_active());
        })
        .unwrap();

    click(visual, "right-panel-hub");
    assert!(visual.debug_bounds("hub-view").is_some());

    // Closing and reopening the sidebar starts back at the hub, not the last tool.
    window
        .update(visual, |shell, window, cx| {
            shell.toggle_right_panel(window, cx);
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |shell, window, cx| {
            shell.toggle_right_panel(window, cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("hub-view").is_some());
    assert!(visual.debug_bounds("panel-terminal").is_none());
}

#[gpui::test]
fn hub_browser_row_opens_the_integrated_browser(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, _, _) = window(cx);
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    window
        .update(visual, |shell, window, cx| {
            shell.toggle_right_panel(window, cx);
        })
        .unwrap();
    visual.run_until_parked();

    click(visual, "hub-tool-browser");
    assert!(visual.debug_bounds("browser-view").is_some());
    assert!(visual.debug_bounds("hub-view").is_none());
    window
        .update(visual, |shell, _, cx| {
            let panel = shell.right_panel.as_ref().unwrap().read(cx);
            assert_eq!(panel.tab(), RightTab::Browser);
            assert!(!panel.hub_active());
        })
        .unwrap();

    click(visual, "right-panel-hub");
    assert!(visual.debug_bounds("hub-view").is_some());
}

#[gpui::test]
fn classic_layout_keeps_its_sidebar_tools_without_the_hub(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, _, _) = window(cx);
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    window
        .update(visual, |shell, _, cx| {
            shell.workspace.classic_layout = true;
            shell.layout_changed(cx);
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            let panel = shell.right_panel.as_ref().unwrap().read(cx);
            assert!(!panel.hub_active());
        })
        .unwrap();
    // The classic left sidebar keeps its Sessions/Files/Changes tabs.
    assert!(
        visual
            .debug_bounds("classic-workspace-tab-sessions")
            .is_some()
    );
    assert!(visual.debug_bounds("right-panel-hub").is_none());
}
