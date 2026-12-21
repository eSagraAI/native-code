//! Surface tests for the unified (Focused) sidebar: the Bots column, its
//! global roster, search/unread narrowing and keyboard stepping. Projects &
//! threads has its own destination and tests.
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

/// Adds a Bot with a stable test id, the way the section's New bot action does.
fn add_bot(
    shell: &mut Shell,
    id: &str,
    name: &str,
    projects: Vec<String>,
    cx: &mut Context<Shell>,
) {
    shell
        .monos
        .as_ref()
        .expect("the Monos manager is always created")
        .update(cx, |monos, cx| {
            monos.roster.monos.push(native_code_core::mono::Mono {
                id: id.into(),
                name: name.into(),
                projects,
                ..Default::default()
            });
            cx.notify();
        });
    shell.invalidate_chrome(cx);
}

#[gpui::test]
fn sidebar_lists_every_bot_regardless_of_the_active_project(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            add_bot(
                shell,
                "bot-one",
                "One",
                vec!["/work/native-code".into()],
                cx,
            );
            add_bot(
                shell,
                "bot-two",
                "Two",
                vec!["/work/another-project".into()],
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    // Both Bots are listed although only one is assigned to the active project.
    assert!(visual.debug_bounds("mono-rail-bot-one").is_some());
    assert!(visual.debug_bounds("mono-rail-bot-two").is_some());
    // Switching the active project keeps every Bot visible and reachable.
    window
        .update(visual, |shell, w, cx| {
            shell.select_project("/work/another-project".into(), w, cx);
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("mono-rail-bot-one").is_some());
    assert!(visual.debug_bounds("mono-rail-bot-two").is_some());
}

#[gpui::test]
fn bots_section_collapses_and_expands_from_its_heading(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            add_bot(shell, "bot-one", "One", vec![], cx)
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(visual.debug_bounds("mono-rail-bot-one").is_some());
    let heading = visual.debug_bounds("sidebar-bots-heading").unwrap();
    visual.simulate_click(heading.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("mono-rail-bot-one").is_none());
    window
        .update(visual, |shell, _, _| {
            assert!(shell.workspace.sidebar_bots_collapsed);
        })
        .unwrap();
    let heading = visual.debug_bounds("sidebar-bots-heading").unwrap();
    visual.simulate_click(heading.center(), Default::default());
    visual.run_until_parked();
    assert!(visual.debug_bounds("mono-rail-bot-one").is_some());
    window
        .update(visual, |shell, _, _| {
            assert!(!shell.workspace.sidebar_bots_collapsed);
        })
        .unwrap();
}

#[gpui::test]
fn bots_column_is_bots_only_without_the_projects_section(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, _) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            add_bot(
                shell,
                "bot-one",
                "One",
                vec!["/work/native-code".into()],
                cx,
            );
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let card = visual
        .debug_bounds("mono-rail-bot-one")
        .expect("the Bot card is listed");
    // OpenBot-grade presence: a 60px card with a 38px avatar, not the old
    // 32px row with a 16px avatar.
    assert_eq!(card.size.height, px(60.));
    let avatar = visual
        .debug_bounds("mono-rail-avatar-bot-one")
        .expect("the card leads with a large Bloub avatar");
    assert_eq!(avatar.size, gpui::size(px(38.), px(38.)));
    assert!(visual.debug_bounds("mono-rail-name-bot-one").is_some());
    assert!(visual.debug_bounds("mono-rail-subtitle-bot-one").is_some());
    // A roster-only Bot has no chat yet: no time, no status dot.
    assert!(visual.debug_bounds("mono-rail-time-bot-one").is_none());
    assert!(visual.debug_bounds("mono-rail-status-bot-one").is_none());
    // The old Projects & threads section left the column: the Bots column
    // only holds Bots, and the destination lives in the icon rail.
    assert!(visual.debug_bounds("sidebar-bots-heading").is_some());
    assert!(visual.debug_bounds("sidebar-projects-heading").is_none());
    assert!(visual.debug_bounds("icon-rail-projects").is_some());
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
            // Collapsing a project in Projects & threads removes its threads
            // from the stepping order.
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
