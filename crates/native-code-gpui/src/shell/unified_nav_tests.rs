//! Surface tests for the unified sidebar navigation: the global Bots section
//! and the project groups that list every project's threads at once, with no
//! modal project selector in between.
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

/// Adds a Bot to the roster the way the section's New bot action does.
fn add_bot(shell: &mut Shell, projects: Vec<String>, cx: &mut Context<Shell>) -> String {
    let id = shell
        .monos
        .as_ref()
        .map(|monos| {
            monos.update(cx, |monos, cx| {
                let id = monos.roster.create(projects).id.clone();
                cx.notify();
                id
            })
        })
        .expect("the Monos manager is always created");
    shell.invalidate_chrome(cx);
    id
}

#[gpui::test]
fn sidebar_lists_every_bot_regardless_of_the_active_project(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    let (first, second) = window
        .update(cx, |shell, _, cx| {
            (
                add_bot(shell, vec!["/work/native-code".into()], cx),
                add_bot(shell, vec!["/work/another-project".into()], cx),
            )
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let first_row = selector(format!("mono-rail-{first}"));
    let second_row = selector(format!("mono-rail-{second}"));
    // Both Bots are listed although only one is assigned to the active project.
    assert!(visual.debug_bounds(first_row).is_some());
    assert!(visual.debug_bounds(second_row).is_some());
    // Switching the active project keeps every Bot visible and reachable.
    window
        .update(visual, |shell, w, cx| {
            shell.select_project("/work/another-project".into(), w, cx);
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds(first_row).is_some());
    assert!(visual.debug_bounds(second_row).is_some());
}

#[gpui::test]
fn bots_section_collapses_and_expands_from_its_heading(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    let id = window
        .update(cx, |shell, _, cx| add_bot(shell, vec![], cx))
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let row = selector(format!("mono-rail-{id}"));
    assert!(visual.debug_bounds(row).is_some());
    let heading = visual.debug_bounds("sidebar-bots-heading").unwrap();
    visual.simulate_click(heading.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds(row).is_none());
    window
        .update(visual, |shell, _, _| {
            assert!(shell.workspace.sidebar_bots_collapsed);
        })
        .unwrap();
    let heading = visual.debug_bounds("sidebar-bots-heading").unwrap();
    visual.simulate_click(heading.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds(row).is_some());
    window
        .update(visual, |shell, _, _| {
            assert!(!shell.workspace.sidebar_bots_collapsed);
        })
        .unwrap();
}

#[gpui::test]
fn bot_cards_lead_the_sidebar_above_the_projects_section(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    let id = window
        .update(cx, |shell, _, cx| {
            add_bot(shell, vec!["/work/native-code".into()], cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let card = visual
        .debug_bounds(selector(format!("mono-rail-{id}")))
        .expect("the Bot card is listed");
    // OpenBot-grade presence: a 60px card with a 38px avatar, not the old
    // 32px row with a 16px avatar.
    assert_eq!(card.size.height, px(60.));
    let avatar = visual
        .debug_bounds(selector(format!("mono-rail-avatar-{id}")))
        .expect("the card leads with a large Bloub avatar");
    assert_eq!(avatar.size, gpui::size(px(38.), px(38.)));
    assert!(
        visual
            .debug_bounds(selector(format!("mono-rail-name-{id}")))
            .is_some()
    );
    assert!(
        visual
            .debug_bounds(selector(format!("mono-rail-subtitle-{id}")))
            .is_some()
    );
    // A roster-only Bot has no chat yet: no time, no status dot.
    assert!(
        visual
            .debug_bounds(selector(format!("mono-rail-time-{id}")))
            .is_none()
    );
    assert!(
        visual
            .debug_bounds(selector(format!("mono-rail-status-{id}")))
            .is_none()
    );
    // Bots lead: their heading and cards sit above Projects & threads.
    let bots = visual.debug_bounds("sidebar-bots-heading").unwrap();
    let projects = visual.debug_bounds("sidebar-projects-heading").unwrap();
    assert!(bots.top() < projects.top());
    assert!(card.top() >= bots.bottom());
    assert!(card.bottom() <= projects.top());
}

#[gpui::test]
fn projects_section_collapses_and_expands_from_its_heading(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let row = selector(format!("sidebar-session-{a}"));
    let group = "sidebar-project-group-/work/another-project";
    assert!(visual.debug_bounds(row).is_some());
    assert!(visual.debug_bounds(group).is_some());
    let heading = visual.debug_bounds("sidebar-projects-heading").unwrap();
    visual.simulate_click(heading.center(), Default::default());
    visual.run_until_parked();
    // The whole section hides: project groups and threads alike.
    assert!(visual.debug_bounds(row).is_none());
    assert!(visual.debug_bounds(group).is_none());
    window
        .update(visual, |shell, _, cx| {
            assert!(shell.workspace.sidebar_projects_collapsed);
            // Keyboard stepping skips the collapsed section entirely.
            assert!(shell.sidebar_navigation_ids(cx).is_empty());
            let saved = shell.latest_state.lock().unwrap().clone();
            let restored = Workspace::restore(Some(&saved), &[], "/work/native-code");
            assert!(restored.sidebar_projects_collapsed);
        })
        .unwrap();
    // Searching expands the section so a query never hides a match.
    window
        .update(visual, |shell, _, cx| {
            shell.query = "codex".into();
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(
        visual.debug_bounds(row).is_some(),
        "searching expands the collapsed section"
    );
    assert!(visual.debug_bounds(group).is_some());
    window
        .update(visual, |shell, _, cx| {
            assert!(shell.workspace.sidebar_projects_collapsed);
            shell.query = String::new();
            shell.invalidate_chrome(cx);
            cx.notify();
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds(row).is_none());
    // Expanding restores the threads.
    let heading = visual.debug_bounds("sidebar-projects-heading").unwrap();
    visual.simulate_click(heading.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds(row).is_some());
    window
        .update(visual, |shell, _, _| {
            assert!(!shell.workspace.sidebar_projects_collapsed);
        })
        .unwrap();
}

#[gpui::test]
fn projects_section_lists_every_project_with_its_threads(cx: &mut TestAppContext) {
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
    // Every project is a group, and the non-active project's thread is
    // visible without entering the project first.
    assert!(
        visual
            .debug_bounds("sidebar-project-group-/work/native-code")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("sidebar-project-group-/work/another-project")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds(selector(format!("sidebar-session-{a}")))
            .is_some()
    );
    assert!(
        visual
            .debug_bounds(selector(format!("sidebar-session-{b}")))
            .is_some()
    );
    // The header keeps no project selector anymore.
    assert!(visual.debug_bounds("sidebar-project-button").is_none());
}

#[gpui::test]
fn opening_another_projects_thread_switches_the_active_project(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let row = visual
        .debug_bounds(selector(format!("sidebar-session-{a}")))
        .unwrap();
    visual.simulate_click(row.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert_eq!(shell.workspace.project, "/work/another-project");
            assert_eq!(shell.workspace.active, Some(a));
        })
        .unwrap();
}

#[gpui::test]
fn project_groups_collapse_and_the_state_persists(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let row = selector(format!("sidebar-session-{a}"));
    assert!(visual.debug_bounds(row).is_some());
    let group = visual
        .debug_bounds("sidebar-project-group-/work/another-project")
        .unwrap();
    visual.simulate_click(group.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds(row).is_none());
    window
        .update(visual, |shell, _, _| {
            assert!(
                shell
                    .workspace
                    .sidebar_collapsed_projects
                    .contains("/work/another-project")
            );
            let saved = shell.latest_state.lock().unwrap().clone();
            let restored = Workspace::restore(Some(&saved), &[], "/work/native-code");
            assert!(
                restored
                    .sidebar_collapsed_projects
                    .contains("/work/another-project")
            );
        })
        .unwrap();
    // Expanding restores the threads.
    let group = visual
        .debug_bounds("sidebar-project-group-/work/another-project")
        .unwrap();
    visual.simulate_click(group.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds(row).is_some());
}

#[gpui::test]
fn project_group_new_thread_button_starts_a_thread_in_that_project(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let plus = visual
        .debug_bounds("sidebar-project-new-/work/another-project")
        .unwrap();
    visual.simulate_click(plus.center(), Default::default());
    visual.run_until_parked();
    window
        .update(visual, |shell, _, cx| {
            assert_eq!(shell.workspace.project, "/work/another-project");
            let active = shell.workspace.active.expect("a new thread opened");
            let session = shell.sessions[&active].read(cx);
            assert_eq!(session.summary.cwd, "/work/another-project");
            assert!(!session.summary.has_messages);
        })
        .unwrap();
}

#[gpui::test]
fn project_group_menu_offers_thread_settings_and_worktree_actions(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let more = visual
        .debug_bounds("sidebar-project-menu-/work/another-project")
        .unwrap();
    visual.simulate_click(more.center(), Default::default());
    visual.run_until_parked();
    for action in [
        "menu-action-new-thread",
        "menu-action-select-project",
        "menu-action-switch-worktree",
        "menu-action-project-theme",
    ] {
        assert!(visual.debug_bounds(action).is_some(), "missing {action}");
    }
    window
        .update(visual, |shell, _, _| {
            assert!(matches!(
                shell.menu.as_ref().map(|open| &open.target),
                Some(MenuTarget::Project { path, rail: false }) if path == "/work/another-project"
            ));
        })
        .unwrap();
}

#[gpui::test]
fn sidebar_stepping_follows_the_unified_project_order(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |shell, _, cx| {
            let ids = shell.sidebar_navigation_ids(cx);
            assert!(ids.contains(&a), "the other project's thread is reachable");
            assert!(ids.contains(&b));
            // Threads appear grouped by project, in the visible project order.
            let mut expected = Vec::new();
            for project in shell.workspace.visible_project_order() {
                expected.extend(
                    ids.iter()
                        .copied()
                        .filter(|id| shell.session_metadata(*id, cx).summary.cwd == project),
                );
            }
            assert_eq!(ids, expected, "groups keep the visible project order");
            // Collapsing a project removes its threads from the stepping order.
            shell
                .workspace
                .sidebar_collapsed_projects
                .insert("/work/another-project".into());
            let collapsed = shell.sidebar_navigation_ids(cx);
            assert!(!collapsed.contains(&a));
            assert!(collapsed.contains(&b));
        })
        .unwrap();
}
