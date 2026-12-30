use super::tests::window;
use crate::right_panel::RightTab;
use crate::settings::Section;
use gpui::TestAppContext;
use native_code_core::capabilities::CapabilityOverride;

fn click(visual: &mut gpui::VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
}

#[gpui::test]
fn computer_pip_opens_drags_resizes_and_closes_without_stealing_focus(cx: &mut TestAppContext) {
    use gpui::{MouseButton, point, px};
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, _, _) = window(cx);
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    window
        .update(visual, |shell, window, cx| {
            shell.open_computer_pip(window, cx)
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("computer-pip-layer").is_some());
    let header = visual.debug_bounds("computer-pip-header").unwrap();
    assert!(visual.debug_bounds("computer-pip-resize").is_some());
    let before = window
        .update(visual, |shell, _, _| shell.workspace.pip_computer)
        .unwrap();
    assert!(before.placed);
    // Dragging the header moves and persists the saved geometry.
    let start = header.center();
    let end = start + point(px(-36.), px(-18.));
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(end, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(end, MouseButton::Left, Default::default());
    visual.run_until_parked();
    let moved = window
        .update(visual, |shell, _, _| shell.workspace.pip_computer)
        .unwrap();
    assert!(
        moved.x < before.x || moved.y < before.y,
        "PiP did not move: {before:?} -> {moved:?}"
    );
    assert!(moved.placed);
    // Closing via its header button hides the card and clears it from overlays.
    let close = visual.debug_bounds("computer-pip-close").unwrap();
    visual.simulate_click(close.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("computer-pip-layer").is_none());
    window
        .update(visual, |shell, window, cx| {
            assert!(!shell.pip_computer_open);
            // Preview preference off refuses to open even when called.
            shell.workspace.preferences.computer_use_preview = false;
            shell.apply_preferences(cx);
            shell.open_computer_pip(window, cx);
            shell.workspace.preferences.computer_use_preview = true;
            shell.apply_preferences(cx);
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("computer-pip-layer").is_none());
}

#[gpui::test]
fn active_capabilities_reads_the_cache_while_the_store_lock_is_held(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, _, _) = window(cx);
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let (sender, receiver) = std::sync::mpsc::channel();
    let (done_sender, done_receiver) = std::sync::mpsc::channel();
    window
        .update(visual, |shell, _, cx| {
            let _ = shell.active_capabilities(cx);
        })
        .unwrap();
    let store = window
        .read_with(visual, |shell, _| shell.store.clone())
        .unwrap();
    let holder = std::thread::spawn(move || {
        let _guard = store.lock().unwrap();
        let _ = sender.send(());
        let _ = done_receiver.recv_timeout(std::time::Duration::from_secs(5));
    });
    receiver.recv().unwrap();
    let started = std::time::Instant::now();
    window
        .update(visual, |shell, _, cx| {
            // First call may resolve once (or read the existing cached value);
            // both calls must never wait on the held store lock.
            let _ = shell.active_capabilities(cx);
            let _ = shell.active_capabilities(cx);
        })
        .unwrap();
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(16),
        "active_capabilities waited on the held store lock: {elapsed:?}"
    );
    let _ = done_sender.send(());
    holder.join().unwrap();
}

#[gpui::test]
fn thread_capabilities_gate_browser_hub_entry_and_persist(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, a, b) = window(cx);
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let active = window
        .update(visual, |shell, window, cx| {
            shell.toggle_right_panel(window, cx);
            shell.workspace.active.unwrap()
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("hub-view").is_some());
    assert!(visual.debug_bounds("hub-tool-browser").is_some());
    assert!(
        window
            .update(visual, |shell, _, cx| shell.active_capabilities(cx).browser)
            .unwrap()
    );

    // Turn Browser off for the active thread: hub row and Browser tab vanish.
    window
        .update(visual, |shell, _, cx| {
            let mut caps = crate::runtime::locked(&shell.store)
                .unwrap()
                .session_capabilities(active)
                .unwrap();
            caps.browser = CapabilityOverride::Off;
            crate::runtime::locked(&shell.store)
                .unwrap()
                .save_session_capabilities(active, &caps)
                .unwrap();
            shell.sync_right_panel(cx);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("hub-tool-browser").is_none());
    window
        .update(visual, |shell, _, cx| {
            assert!(!shell.active_capabilities(cx).browser);
            let panel = shell.right_panel.as_ref().unwrap().read(cx);
            assert!(!panel.tabs().contains(&RightTab::Browser));
            let store = crate::runtime::locked(&shell.store).unwrap();
            assert_eq!(
                store.session_capabilities(active).unwrap().browser,
                CapabilityOverride::Off
            );
        })
        .unwrap();
    // Another thread still inherits the global Browser default (on).
    window
        .update(visual, |shell, _, cx| {
            let other = if active == a { b } else { a };
            assert!(
                crate::runtime::locked(&shell.store)
                    .unwrap()
                    .resolve_session_capabilities(other, None)
                    .browser
            );
            // The global default remains untouched by a thread override.
            assert!(shell.workspace.preferences.browser_enabled);
            // Restore Inherit: the hub row returns immediately.
            let mut caps = crate::runtime::locked(&shell.store)
                .unwrap()
                .session_capabilities(active)
                .unwrap();
            caps.browser = CapabilityOverride::Inherit;
            crate::runtime::locked(&shell.store)
                .unwrap()
                .save_session_capabilities(active, &caps)
                .unwrap();
            shell.sync_right_panel(cx);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("hub-tool-browser").is_some());

    // Computer Use is a global-only switch: an old saved thread override has
    // no effect and follows Preferences -> computer_use_enabled.
    window
        .update(visual, |shell, _, cx| {
            let before = shell.active_capabilities(cx);
            assert!(!before.computer);
            crate::runtime::locked(&shell.store)
                .unwrap()
                .save_setting(
                    &format!("session-capabilities:{active}"),
                    r#"{"computer":"on"}"#,
                )
                .unwrap();
            assert!(
                !shell.active_capabilities(cx).computer,
                "legacy per-thread Computer Use override is ignored"
            );
            shell.workspace.preferences.computer_use_enabled = true;
            shell.apply_preferences(cx);
            assert!(shell.active_capabilities(cx).computer);
            shell.workspace.preferences.computer_use_enabled = false;
            shell.apply_preferences(cx);
            let mut caps = crate::runtime::locked(&shell.store)
                .unwrap()
                .session_capabilities(active)
                .unwrap();
            caps.browser = CapabilityOverride::Inherit;
            crate::runtime::locked(&shell.store)
                .unwrap()
                .save_session_capabilities(active, &caps)
                .unwrap();
        })
        .unwrap();
}

#[gpui::test]
fn settings_computer_use_page_renders_and_toggles_persist(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (window, _, _) = window(cx);
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    window
        .update(visual, |shell, window, cx| {
            shell.open_settings(Section::ComputerUse, window, cx);
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("settings-page-header").is_some());
    assert!(
        visual
            .debug_bounds("settings-row-computer-use-enabled")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-toggle-computer-background-only")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-toggle-browser-enabled")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("settings-disclosure-computer-advanced")
            .is_some()
    );
    // Background-only is on by default and can be toggled while persisting.
    let before = window
        .update(visual, |shell, _, _| {
            shell.workspace.preferences.computer_background_only
        })
        .unwrap();
    assert!(before);
    let toggle = visual
        .debug_bounds("settings-toggle-computer-background-only")
        .unwrap();
    visual.simulate_click(toggle.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            assert!(!shell.workspace.preferences.computer_background_only);
            assert!(!shell.active_capabilities(cx).computer);
            // Restore default for subsequent tests.
            shell.workspace.preferences.computer_background_only = true;
            shell.apply_preferences(cx);
        })
        .unwrap();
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
