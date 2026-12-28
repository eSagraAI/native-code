//! Surface tests for the first-level Projects & threads destination.
use super::*;
use crate::shell::tests::window;
use gpui::{TestAppContext, VisualTestContext};

fn bind(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_reduce_motion(true);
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

    // Escape undoes the filter first, and only then leaves the page.
    press_key(visual, "escape");
    assert!(visual.debug_bounds("project-thread-1").is_none());
    assert!(visual.debug_bounds("project-thread-2").is_some());
    window
        .read_with(visual, |shell, _| {
            assert_eq!(
                shell.active_app_view,
                Some(crate::workspace::AppView::Projects)
            );
        })
        .unwrap();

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

    // New thread in another project opens the selector prefilled with that
    // project; confirming switches to it and opens a blank thread.
    let new_thread = visual
        .debug_bounds("project-new-/work/another-project")
        .unwrap();
    visual.simulate_click(new_thread.center(), Default::default());
    settle(visual);
    assert!(visual.debug_bounds("new-thread-dialog").is_some());
    click_selector(visual, "new-thread-create");
    settle(visual);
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
fn projects_view_collapses_projects_and_keeps_one_column(cx: &mut TestAppContext) {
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
    settle(visual);
    let first = visual
        .debug_bounds("project-card-/work/native-code")
        .unwrap();
    let second = visual
        .debug_bounds("project-card-/work/another-project")
        .unwrap();
    assert!((first.left() - second.left()).abs() <= px(1.));
    assert!(first.bottom() <= second.top() || second.bottom() <= first.top());

    // A wide window keeps one reading column: projects with threads never
    // sit side by side with different heights.
    visual.simulate_resize(gpui::size(px(1500.), px(900.)));
    settle(visual);
    let first = visual
        .debug_bounds("project-card-/work/native-code")
        .unwrap();
    let second = visual
        .debug_bounds("project-card-/work/another-project")
        .unwrap();
    assert_eq!(first.left(), second.left());
    assert_eq!(first.right(), second.right());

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

fn settle(visual: &mut VisualTestContext) {
    visual.run_until_parked();
    visual.refresh().unwrap();
    visual.update(|window, cx| window.simulate_next_frame(cx));
    visual.run_until_parked();
    visual.refresh().unwrap();
}

fn click_selector(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Default::default());
    settle(visual);
}

/// Keyboard activation in GPUI clicks on key up; the test harness only sends
/// key down, so tests pair the keystroke with its release explicitly.
fn press_key(visual: &mut VisualTestContext, key: &str) {
    visual.simulate_keystrokes(key);
    visual.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).expect("valid keystroke"),
    });
    settle(visual);
}

fn projects_counts(
    window: gpui::WindowHandle<Shell>,
    visual: &VisualTestContext,
) -> crate::projects_threads::Counts {
    window
        .read_with(visual, |shell, cx| {
            shell
                .projects_view
                .as_ref()
                .expect("projects view is open")
                .read(cx)
                .counts_for_test()
        })
        .unwrap()
}

fn visible_thread_ids(window: gpui::WindowHandle<Shell>, visual: &VisualTestContext) -> Vec<i64> {
    window
        .read_with(visual, |shell, cx| {
            shell
                .projects_view
                .as_ref()
                .expect("projects view is open")
                .read(cx)
                .visible_thread_ids_for_test()
        })
        .unwrap()
}

#[gpui::test]
fn projects_view_thread_menu_archives_restores_copies_and_offers_undo(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    assert_eq!((a, b), (1, 2));
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    open_projects(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        projects_counts(window, visual),
        crate::projects_threads::Counts {
            projects: 2,
            threads: 2,
            running: 0,
            changed: 0,
            archived: 0,
        }
    );
    assert_eq!(visible_thread_ids(window, visual), vec![1, 2]);
    assert!(
        visual
            .debug_bounds("project-thread-chip-changed-1")
            .is_none()
    );
    assert!(
        visual
            .debug_bounds("project-thread-chip-archived-1")
            .is_none()
    );

    // The hover/context action opens the thread menu without opening the thread.
    click_selector(visual, "project-thread-menu-2");
    window
        .read_with(visual, |shell, _| {
            assert_eq!(
                shell.active_app_view,
                Some(crate::workspace::AppView::Projects)
            );
        })
        .unwrap();
    for action in [
        "menu-action-open",
        "menu-action-open-window",
        "menu-action-rename",
        "menu-action-copy-id",
        "menu-action-copy-path",
        "menu-action-archive",
        "menu-action-delete",
    ] {
        assert!(visual.debug_bounds(action).is_some(), "missing {action}");
    }
    assert!(visual.debug_bounds("menu-action-stop").is_none());
    assert!(visual.debug_bounds("menu-action-restore").is_none());
    assert!(visual.debug_bounds("menu-action-copy-link").is_none());

    // Open in window pops the thread out without leaving Projects & threads.
    click_selector(visual, "menu-action-open-window");
    window
        .read_with(visual, |shell, _| {
            assert!(shell.thread_popups.contains_key(&b));
            assert_eq!(
                shell.active_app_view,
                Some(crate::workspace::AppView::Projects)
            );
        })
        .unwrap();
    window
        .update(visual, |shell, _, cx| shell.close_thread_popup(b, cx))
        .unwrap();
    settle(visual);

    // Copy session ID and working folder.
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-copy-id");
    let copied_id = visual.read_from_clipboard().and_then(|item| item.text());
    let persisted = window
        .read_with(visual, |shell, _| {
            locked(&shell.store)
                .and_then(|store| store.persisted_session_id(b))
                .unwrap()
        })
        .unwrap();
    assert_eq!(copied_id.as_deref(), Some(persisted.as_str()));
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-copy-path");
    assert_eq!(
        visual.read_from_clipboard().and_then(|item| item.text()),
        Some("/work/native-code".into())
    );

    // Archiving an idle clean thread is immediate, refreshes counters/filters
    // and offers Undo.
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-archive");
    window
        .read_with(visual, |shell, _| {
            assert!(shell.session_summaries[&b].archived);
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-2").is_none());
    assert!(visual.debug_bounds("project-thread-1").is_some());
    assert_eq!(
        projects_counts(window, visual),
        crate::projects_threads::Counts {
            projects: 1,
            threads: 1,
            running: 0,
            changed: 0,
            archived: 1,
        }
    );
    assert_eq!(visible_thread_ids(window, visual), vec![1]);
    assert!(visual.debug_bounds("archive-undo-toast").is_some());
    click_selector(visual, "archive-undo-action");
    window
        .read_with(visual, |shell, _| {
            assert!(!shell.session_summaries[&b].archived);
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-2").is_some());
    assert_eq!(
        projects_counts(window, visual),
        crate::projects_threads::Counts {
            projects: 2,
            threads: 2,
            running: 0,
            changed: 0,
            archived: 0,
        }
    );

    // Archived tab: archived chip, restore action and empty state after restore.
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-archive");
    click_selector(visual, "projects-filter-archived");
    assert!(visual.debug_bounds("project-thread-2").is_some());
    assert!(visual.debug_bounds("project-thread-1").is_none());
    assert!(
        visual
            .debug_bounds("project-thread-chip-archived-2")
            .is_some()
    );
    assert_eq!(
        projects_counts(window, visual),
        crate::projects_threads::Counts {
            projects: 1,
            threads: 1,
            running: 0,
            changed: 0,
            archived: 1,
        }
    );
    click_selector(visual, "project-thread-menu-2");
    assert!(visual.debug_bounds("menu-action-restore").is_some());
    assert!(visual.debug_bounds("menu-action-archive").is_none());
    click_selector(visual, "menu-action-restore");
    window
        .read_with(visual, |shell, _| {
            assert!(!shell.session_summaries[&b].archived);
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-2").is_none());
    assert!(visual.debug_bounds("projects-empty").is_some());
    assert_eq!(projects_counts(window, visual).archived, 0);
    click_selector(visual, "projects-empty-action");
    window
        .read_with(visual, |shell, cx| {
            assert_eq!(
                shell
                    .projects_view
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .filter_for_test(),
                crate::projects_threads::Filter::All
            );
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-2").is_some());
    assert!(visual.debug_bounds("project-thread-1").is_some());

    // Deleting from the Archived tab is permanent after the native confirmation.
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-archive");
    click_selector(visual, "projects-filter-archived");
    assert!(visual.debug_bounds("project-thread-2").is_some());
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-delete");
    assert!(visual.has_pending_prompt());
    visual.simulate_prompt_answer("Delete");
    settle(visual);
    settle(visual);
    window
        .read_with(visual, |shell, cx| {
            assert!(!shell.session_summaries.contains_key(&b));
            assert_eq!(
                locked(&shell.store)
                    .unwrap()
                    .sessions()
                    .unwrap()
                    .iter()
                    .filter(|session| session.id == b)
                    .count(),
                0
            );
            assert_eq!(
                shell
                    .projects_view
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .counts_for_test()
                    .archived,
                0
            );
        })
        .unwrap();
    assert!(visual.debug_bounds("projects-empty").is_some());
}

#[gpui::test]
fn projects_view_thread_menu_renames_stops_and_deletes_with_confirmation(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    assert_eq!((a, b), (1, 2));
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| {
                session.summary.has_messages = true;
                session.busy = true;
            });
            shell.session_details.insert(
                b,
                native_code_core::store::MobileSessionMetadata {
                    model: Some("gpt-6.1-sol".into()),
                    effort: Some("high".into()),
                    branch: Some("feature/projects".into()),
                    ..Default::default()
                },
            );
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    open_projects(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert_eq!(
        projects_counts(window, visual),
        crate::projects_threads::Counts {
            projects: 2,
            threads: 2,
            running: 1,
            changed: 0,
            archived: 0,
        }
    );
    assert!(
        visual
            .debug_bounds("project-thread-state-2-working")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("project-chip-running-/work/native-code")
            .is_some()
    );
    assert!(visual.debug_bounds("project-thread-branch-2").is_some());

    // Stop the running thread from its menu; the state chip and counters update.
    click_selector(visual, "project-thread-menu-2");
    assert!(visual.debug_bounds("menu-action-stop").is_some());
    click_selector(visual, "menu-action-stop");
    window
        .read_with(visual, |shell, cx| {
            assert!(!shell.sessions[&b].read(cx).busy);
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-state-2-idle").is_some());
    assert_eq!(projects_counts(window, visual).running, 0);
    assert!(
        visual
            .debug_bounds("project-chip-running-/work/native-code")
            .is_none()
    );

    // Rename inline: the row swaps to a focused field; Enter saves and refreshes.
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-rename");
    window
        .read_with(visual, |shell, cx| {
            assert_eq!(
                shell
                    .projects_view
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .renaming_for_test(),
                Some(b)
            );
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-rename-2").is_some());
    visual.simulate_input("Renamed from Projects");
    visual.simulate_keystrokes("enter");
    settle(visual);
    window
        .read_with(visual, |shell, cx| {
            assert_eq!(
                shell.session_metadata(b, cx).display_title(),
                "Renamed from Projects"
            );
            assert_eq!(
                shell
                    .projects_view
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .renaming_for_test(),
                None
            );
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-rename-2").is_none());
    assert!(visual.debug_bounds("project-thread-title-2").is_some());

    // Escape cancels an inline rename without changing the title.
    window
        .update(visual, |shell, window, cx| {
            let view = shell.projects_view.clone().unwrap();
            view.update(cx, |view, cx| view.begin_rename(a, window, cx));
        })
        .unwrap();
    settle(visual);
    assert!(visual.debug_bounds("project-thread-rename-1").is_some());
    visual.simulate_keystrokes("escape");
    settle(visual);
    assert!(visual.debug_bounds("project-thread-rename-1").is_none());
    window
        .read_with(visual, |shell, cx| {
            assert_eq!(shell.session_metadata(a, cx).display_title(), "New session");
            assert_eq!(
                shell
                    .projects_view
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .renaming_for_test(),
                None
            );
        })
        .unwrap();

    // Delete asks first; Cancel keeps the thread, Delete removes it for good.
    click_selector(visual, "project-thread-menu-1");
    click_selector(visual, "menu-action-delete");
    assert!(visual.has_pending_prompt());
    let (message, _) = visual.pending_prompt().unwrap();
    assert!(message.contains("Delete"), "prompt was {message}");
    visual.simulate_prompt_answer("Cancel");
    settle(visual);
    assert!(visual.debug_bounds("project-thread-1").is_some());
    window
        .read_with(visual, |shell, _| {
            assert!(shell.session_summaries.contains_key(&a));
        })
        .unwrap();

    click_selector(visual, "project-thread-menu-1");
    click_selector(visual, "menu-action-delete");
    assert!(visual.has_pending_prompt());
    visual.simulate_prompt_answer("Delete");
    settle(visual);
    settle(visual);
    window
        .read_with(visual, |shell, cx| {
            assert!(!shell.session_summaries.contains_key(&a));
            assert!(!shell.sessions.contains_key(&a));
            assert_eq!(
                locked(&shell.store)
                    .unwrap()
                    .sessions()
                    .unwrap()
                    .iter()
                    .filter(|s| s.id == a)
                    .count(),
                0,
                "deleted thread is gone from the store"
            );
            assert_eq!(
                shell
                    .projects_view
                    .as_ref()
                    .unwrap()
                    .read(cx)
                    .visible_thread_ids_for_test(),
                vec![b]
            );
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-1").is_none());
    assert_eq!(
        projects_counts(window, visual),
        crate::projects_threads::Counts {
            projects: 1,
            threads: 1,
            running: 0,
            changed: 0,
            archived: 0,
        }
    );
}

#[gpui::test]
fn projects_view_archiving_active_work_requires_confirmation(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    assert_eq!((a, b), (1, 2));
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| {
                session.summary.has_messages = true;
                session.busy = true;
            });
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    open_projects(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);

    // A running thread asks before archiving; Cancel leaves everything intact.
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-archive");
    assert!(visual.has_pending_prompt());
    let (message, _) = visual.pending_prompt().unwrap();
    assert!(message.contains("Archive"), "prompt was {message}");
    visual.simulate_prompt_answer("Cancel");
    settle(visual);
    window
        .read_with(visual, |shell, _| {
            assert!(!shell.session_summaries[&b].archived);
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-2").is_some());

    // Confirming archives, stops the running turn and removes it from All.
    click_selector(visual, "project-thread-menu-2");
    click_selector(visual, "menu-action-archive");
    assert!(visual.has_pending_prompt());
    visual.simulate_prompt_answer("Archive");
    settle(visual);
    settle(visual);
    window
        .read_with(visual, |shell, cx| {
            assert!(shell.session_summaries[&b].archived);
            assert!(!shell.sessions[&b].read(cx).busy);
        })
        .unwrap();
    assert!(visual.debug_bounds("project-thread-2").is_none());
    assert_eq!(projects_counts(window, visual).archived, 1);

    // A thread with an active worktree also counts as work and asks first.
    window
        .update(visual, |shell, _, cx| {
            shell.session_details.insert(
                a,
                native_code_core::store::MobileSessionMetadata {
                    worktree_cwd: Some("/work/another-project-wt".into()),
                    ..Default::default()
                },
            );
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    settle(visual);
    assert!(
        visual
            .debug_bounds("project-thread-chip-changed-1")
            .is_some()
    );
    assert!(
        visual
            .debug_bounds("project-chip-changed-/work/another-project")
            .is_some()
    );
    click_selector(visual, "project-thread-menu-1");
    click_selector(visual, "menu-action-archive");
    assert!(
        visual.has_pending_prompt(),
        "a worktree thread asks before archiving"
    );
    visual.simulate_prompt_answer("Cancel");
    settle(visual);
    window
        .read_with(visual, |shell, _| {
            assert!(!shell.session_summaries[&a].archived);
        })
        .unwrap();
}

#[gpui::test]
fn projects_view_project_menu_has_real_actions_and_toggles_collapse(cx: &mut TestAppContext) {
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

    click_selector(visual, "project-menu-/work/another-project");
    for action in [
        "menu-action-new-thread",
        "menu-action-select-project",
        "menu-action-switch-worktree",
        "menu-action-toggle-collapsed",
        "menu-action-project-theme",
        "menu-action-background",
        "menu-action-reveal",
        "menu-action-archive",
        "menu-action-delete",
    ] {
        assert!(visual.debug_bounds(action).is_some(), "missing {action}");
    }
    // Collapse from the menu hides the project's threads and persists.
    click_selector(visual, "menu-action-toggle-collapsed");
    assert!(visual.debug_bounds("project-thread-1").is_none());
    window
        .read_with(visual, |shell, _| {
            assert!(
                shell
                    .workspace
                    .sidebar_collapsed_projects
                    .contains("/work/another-project")
            );
        })
        .unwrap();
    click_selector(visual, "project-menu-/work/another-project");
    click_selector(visual, "menu-action-toggle-collapsed");
    assert!(visual.debug_bounds("project-thread-1").is_some());
    window
        .read_with(visual, |shell, _| {
            assert!(
                !shell
                    .workspace
                    .sidebar_collapsed_projects
                    .contains("/work/another-project")
            );
        })
        .unwrap();

    // New thread from the project menu opens the selector prefilled with that
    // project; confirming switches project and opens a blank thread.
    click_selector(visual, "project-menu-/work/another-project");
    click_selector(visual, "menu-action-new-thread");
    settle(visual);
    assert!(visual.debug_bounds("new-thread-dialog").is_some());
    click_selector(visual, "new-thread-create");
    settle(visual);
    window
        .read_with(visual, |shell, cx| {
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
fn projects_view_right_click_opens_the_thread_menu(cx: &mut TestAppContext) {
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
    let row = visual.debug_bounds("project-thread-2").unwrap();
    visual.simulate_mouse_down(row.center(), gpui::MouseButton::Right, Default::default());
    settle(visual);
    assert!(visual.debug_bounds("menu-action-open").is_some());
    assert!(visual.debug_bounds("menu-action-archive").is_some());
    window
        .read_with(visual, |shell, _| {
            assert_eq!(
                shell.active_app_view,
                Some(crate::workspace::AppView::Projects)
            );
        })
        .unwrap();
}

#[gpui::test]
fn projects_view_thread_rows_are_keyboard_accessible(cx: &mut TestAppContext) {
    bind(cx);
    let (window, a, b) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    open_projects(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let focus_row = |visual: &mut VisualTestContext, id: i64| {
        window
            .update(visual, |shell, window, cx| {
                let view = shell.projects_view.clone().unwrap();
                view.update(cx, |view, cx| {
                    assert!(view.focus_thread_for_test(id, window, cx));
                });
            })
            .unwrap();
        settle(visual);
    };

    // F10 opens the thread menu against the row; Escape closes it.
    focus_row(visual, b);
    press_key(visual, "f10");
    assert!(visual.debug_bounds("menu-action-open").is_some());
    assert!(visual.debug_bounds("menu-action-archive").is_some());
    press_key(visual, "escape");
    assert!(visual.debug_bounds("menu-action-open").is_none());

    // F2 renames inline; Escape cancels.
    focus_row(visual, b);
    press_key(visual, "f2");
    assert!(visual.debug_bounds("project-thread-rename-2").is_some());
    press_key(visual, "escape");
    assert!(visual.debug_bounds("project-thread-rename-2").is_none());

    // Delete asks for confirmation before removing anything.
    focus_row(visual, a);
    press_key(visual, "delete");
    assert!(visual.has_pending_prompt());
    visual.simulate_prompt_answer("Cancel");
    settle(visual);
    assert!(visual.debug_bounds("project-thread-1").is_some());

    // Enter opens the focused thread.
    focus_row(visual, b);
    press_key(visual, "enter");
    window
        .read_with(visual, |shell, _| {
            assert_eq!(shell.workspace.active, Some(b));
            assert_eq!(shell.active_app_view, None);
        })
        .unwrap();
}

#[gpui::test]
fn projects_view_opens_from_the_classic_project_rail(cx: &mut TestAppContext) {
    bind(cx);
    let (window, _, b) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            shell.sessions[&b].update(cx, |session, _| session.summary.has_messages = true);
            shell.workspace.classic_layout = true;
            shell.invalidate_chrome(cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.refresh().unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    let nav = visual
        .debug_bounds("rail-view-projects")
        .or_else(|| visual.debug_bounds("sidebar-navigation-Projects & threads"))
        .expect("Projects & threads is reachable from the classic project rail");
    visual.simulate_click(nav.center(), Default::default());
    settle(visual);
    window
        .read_with(visual, |shell, _| {
            assert_eq!(
                shell.active_app_view,
                Some(crate::workspace::AppView::Projects)
            );
        })
        .unwrap();
    assert!(visual.debug_bounds("projects-view").is_some());
    assert!(
        visual
            .debug_bounds("project-card-/work/native-code")
            .is_some()
    );
    assert!(visual.debug_bounds("project-thread-2").is_some());
    assert!(visual.debug_bounds("project-rail-frame").is_some());

    // Thread actions work the same beside the classic rail and sidebar.
    click_selector(visual, "project-thread-menu-2");
    assert!(visual.debug_bounds("menu-action-archive").is_some());
    visual.simulate_keystrokes("escape");
    settle(visual);
    assert!(visual.debug_bounds("menu-action-archive").is_none());

    // Closing the destination returns to the workspace beside the rail.
    window
        .update(visual, |shell, window, cx| shell.close_app_view(window, cx))
        .unwrap();
    settle(visual);
    window
        .read_with(visual, |shell, _| {
            assert_eq!(shell.active_app_view, None);
        })
        .unwrap();
    assert!(visual.debug_bounds("projects-view").is_none());
}
