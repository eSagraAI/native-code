//! Surface tests for the first-level Projects & threads destination.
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

fn open_projects(window: gpui::WindowHandle<Shell>, cx: &mut TestAppContext) {
    window
        .update(cx, |shell, window, cx| shell.open_projects(window, cx))
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
}

#[gpui::test]
fn projects_destination_opens_from_the_rail_and_opens_threads(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    // The in-memory fixture creates `a` then `b`, so their row selectors are
    // stable across runs.
    assert_eq!((a, b), (1, 2));
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.sessions[&a].update(cx, |session, _| {
                session.summary.title = "Quarterly planning".into();
            });
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let rail = visual.debug_bounds("icon-rail-projects").unwrap();
    visual.simulate_click(rail.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    window
        .read_with(visual, |shell, _| {
            assert_eq!(
                shell.active_app_view,
                Some(crate::workspace::AppView::Projects)
            );
            assert_eq!(shell.app_view_label(), Some("Projects & threads"));
            assert!(
                shell
                    .workspace
                    .title_order
                    .contains(&crate::workspace::TitleTab::App(
                        crate::workspace::AppView::Projects
                    ))
            );
        })
        .unwrap();
    assert!(visual.debug_bounds("projects-view").is_some());
    assert!(visual.debug_bounds("projects-title").is_some());
    assert!(visual.debug_bounds("projects-count").is_some());
    assert!(
        visual
            .debug_bounds("project-card-/work/native-code")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("project-card-/work/another-project")
            .is_some()
    );
    assert!(visual.debug_bounds("project-thread-1").is_some());
    assert!(visual.debug_bounds("project-thread-2").is_some());
    assert!(visual.debug_bounds("project-thread-state-1-idle").is_some());
    assert!(visual.debug_bounds("project-thread-title-1").is_some());
    assert!(visual.debug_bounds("project-thread-snippet-1").is_some());

    // Clicking a thread opens it and leaves the destination.
    let row = visual.debug_bounds("project-thread-1").unwrap();
    visual.simulate_click(row.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert_eq!(shell.workspace.active, Some(a));
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert_eq!(shell.active_app_view, None);
        })
        .unwrap();

    // The keyboard shortcut opens the destination again; the rail icon toggles it.
    visual.dispatch_action(OpenProjects);
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| {
            assert_eq!(
                shell.active_app_view,
                Some(crate::workspace::AppView::Projects)
            );
        })
        .unwrap();
    let rail = visual.debug_bounds("icon-rail-projects").unwrap();
    visual.simulate_click(rail.center(), Default::default());
    visual.run_until_parked();
    window
        .read_with(visual, |shell, _| assert_eq!(shell.active_app_view, None))
        .unwrap();
}

#[gpui::test]
fn projects_view_filters_search_empty_state_menu_and_new_thread(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    assert_eq!((a, b), (1, 2));
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| {
                session.summary.has_messages = true;
                session.summary.title = "Review the rail".into();
                session.busy = true;
            });
            shell.sessions[&a].update(cx, |session, _| {
                session.summary.archived = true;
            });
            shell.session_details.insert(
                b,
                native_code_core::store::MobileSessionMetadata {
                    model: Some("gpt-6.1-sol".into()),
                    branch: Some("feature/projects".into()),
                    worktree_cwd: Some("/work/native-code-wt".into()),
                    ..Default::default()
                },
            );
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    open_projects(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);

    // All: the archived thread is hidden; the running thread is visible.
    assert!(visual.debug_bounds("project-thread-2").is_some());
    assert!(visual.debug_bounds("project-thread-1").is_none());
    assert!(
        visual
            .debug_bounds("project-thread-state-2-working")
            .is_some()
    );

    let running = visual.debug_bounds("projects-filter-running").unwrap();
    visual.simulate_click(running.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-thread-2").is_some());
    assert!(visual.debug_bounds("project-thread-1").is_none());

    let changed = visual.debug_bounds("projects-filter-changed").unwrap();
    visual.simulate_click(changed.center(), Default::default());
    visual.run_until_parked();
    assert!(
        visual.debug_bounds("project-thread-2").is_some(),
        "a worktree or uncommitted work counts as changes"
    );

    let archived = visual.debug_bounds("projects-filter-archived").unwrap();
    visual.simulate_click(archived.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-thread-1").is_some());
    assert!(visual.debug_bounds("project-thread-2").is_none());

    let all = visual.debug_bounds("projects-filter-all").unwrap();
    visual.simulate_click(all.center(), Default::default());
    visual.run_until_parked();

    // Search narrows by branch/model/snippet; no match shows an empty state.
    window
        .update(visual, |shell, _, cx| {
            shell
                .projects_view
                .as_ref()
                .unwrap()
                .update(cx, |view, cx| view.set_query_for_test("no-such-thread", cx));
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("projects-empty").is_some());
    let clear = visual.debug_bounds("projects-empty-action").unwrap();
    visual.simulate_click(clear.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-thread-2").is_some());
    window
        .update(visual, |shell, _, cx| {
            shell
                .projects_view
                .as_ref()
                .unwrap()
                .update(cx, |view, cx| {
                    view.set_query_for_test("feature/projects", cx)
                });
        })
        .unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-thread-2").is_some());
    assert!(visual.debug_bounds("project-thread-1").is_none());
    window
        .update(visual, |shell, _, cx| {
            shell
                .projects_view
                .as_ref()
                .unwrap()
                .update(cx, |view, cx| view.set_query_for_test("", cx));
        })
        .unwrap();
    visual.run_until_parked();

    // Project actions reuse the project menu.
    let menu = visual
        .debug_bounds("project-menu-/work/native-code")
        .unwrap();
    visual.simulate_click(menu.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("menu-action-new-thread").is_some());
    window
        .update(visual, |shell, _, cx| shell.close_menu(cx))
        .unwrap();
    visual.run_until_parked();

    // New thread in another project switches to it and opens a blank thread.
    let new_thread = visual
        .debug_bounds("project-new-/work/another-project")
        .unwrap();
    visual.simulate_click(new_thread.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert_eq!(shell.active_app_view, None);
            let active = shell.workspace.active.expect("a new thread opened");
            let summary = &shell.session_metadata(active, cx).summary;
            assert_eq!(summary.cwd, "/work/another-project");
            assert!(!summary.has_messages);
        })
        .unwrap();
}

#[gpui::test]
fn projects_view_collapses_projects_and_uses_one_column_when_narrow(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, b) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    open_projects(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);

    // Narrow window: project cards stack in one column.
    visual.simulate_resize(gpui::size(px(900.), px(700.)));
    visual.run_until_parked();
    visual.refresh().unwrap();
    let first = visual
        .debug_bounds("project-card-/work/native-code")
        .unwrap();
    let second = visual
        .debug_bounds("project-card-/work/another-project")
        .unwrap();
    assert!((first.left() - second.left()).abs() <= px(1.));
    assert!(first.bottom() <= second.top() || second.bottom() <= first.top());

    // Wide window: cards share the horizontal row.
    visual.simulate_resize(gpui::size(px(1500.), px(900.)));
    visual.run_until_parked();
    visual.refresh().unwrap();
    let first = visual
        .debug_bounds("project-card-/work/native-code")
        .unwrap();
    let second = visual
        .debug_bounds("project-card-/work/another-project")
        .unwrap();
    assert!((first.left() - second.left()).abs() > px(50.));

    // Collapsing a project hides its threads and persists the choice.
    let toggle = visual
        .debug_bounds("project-toggle-/work/native-code")
        .unwrap();
    visual.simulate_click(toggle.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("project-thread-2").is_none());
    window
        .read_with(visual, |shell, _| {
            assert!(
                shell
                    .workspace
                    .sidebar_collapsed_projects
                    .contains("/work/native-code")
            );
            let saved = shell.latest_state.lock().unwrap().clone();
            let restored = Workspace::restore(Some(&saved), &[], "/work/native-code");
            assert!(
                restored
                    .sidebar_collapsed_projects
                    .contains("/work/native-code")
            );
        })
        .unwrap();
    let toggle = visual
        .debug_bounds("project-toggle-/work/native-code")
        .unwrap();
    visual.simulate_click(toggle.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("project-thread-2").is_some());
}
