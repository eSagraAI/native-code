//! End-to-end To-dos navigation inside the Shell: turning a To-do into a
//! linked conversation and opening that thread back from the board.
use super::*;
use gpui::{TestAppContext, VisualTestContext, WindowHandle};
use native_code_core::store::Store;
use native_code_core::todos::{TodoCreate, TodoStatus};
use std::sync::{Arc, Mutex};

fn settle(visual: &mut VisualTestContext) {
    for _ in 0..6 {
        visual.run_until_parked();
    }
    visual.refresh().unwrap();
}

fn card_point(visual: &mut VisualTestContext, lane: &'static str) -> gpui::Point<gpui::Pixels> {
    let lane = visual.debug_bounds(lane).expect("lane bounds");
    gpui::point(lane.center().x, lane.top() + px(96.))
}

#[gpui::test]
fn working_on_a_todo_opens_a_linked_thread_with_a_preloaded_prompt(cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let root =
        std::env::temp_dir().join(format!("native-todos-{}", native_code_core::mono::new_id()));
    let project = root.join("atlas-app");
    std::fs::create_dir_all(&project).unwrap();
    let project = project.to_string_lossy().into_owned();
    let store = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
    let creator = store.create("codex", &project).unwrap();
    let other = store.create("claude", &project).unwrap();
    let todo = store
        .create_todo(&TodoCreate {
            title: "Polish release readiness report".into(),
            body: "## Checklist\n- [ ] Tighten rollout\n- [ ] Link artifact".into(),
            project: Some(project.clone()),
            ..Default::default()
        })
        .unwrap();
    let store = Arc::new(Mutex::new(store));
    let shell_store = store.clone();
    let window: WindowHandle<Shell> = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                Shell::new(
                    shell_store,
                    vec![creator.clone(), other.clone()],
                    project.clone(),
                    None,
                    cx,
                )
            })
        })
        .unwrap()
    });
    cx.run_until_parked();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    window
        .update(visual, |shell, window, cx| shell.open_todos(window, cx))
        .unwrap();
    settle(visual);
    assert_eq!(
        window
            .read_with(visual, |shell, _| shell.app_view_label())
            .unwrap(),
        Some("To-dos")
    );

    // Open the card and start a thread from the detail drawer.
    let card = card_point(visual, "todo-lane-todo");
    visual.simulate_click(card, Default::default());
    settle(visual);
    assert!(visual.debug_bounds("todo-detail").is_some());
    let start = visual.debug_bounds("todo-detail-start-thread").unwrap();
    visual.simulate_click(start.center(), Default::default());
    settle(visual);

    let (new_id, active, title, prompt, linked, status, provider) = window
        .read_with(visual, |shell, cx| {
            let active = shell.workspace.active.unwrap();
            let view = shell.sessions[&active].read(cx);
            let title = view.summary.title.clone();
            let prompt = view.input.read(cx).content.to_string();
            let todo = locked(&shell.store)
                .unwrap()
                .get_todo(&todo.id)
                .unwrap()
                .unwrap();
            (
                active,
                active,
                title,
                prompt,
                todo.session_id,
                todo.status,
                todo.session_provider,
            )
        })
        .unwrap();
    assert_ne!(new_id, creator.id);
    assert_ne!(new_id, other.id);
    assert_eq!(linked, Some(new_id));
    assert_eq!(status, TodoStatus::InProgress);
    assert!(provider.is_some());
    assert_eq!(title, "Polish release readiness report");
    assert!(prompt.starts_with("Work on this to-do: Polish release readiness report"));
    assert!(prompt.contains("- [ ] Tighten rollout"));
    assert!(prompt.contains(&format!("To-do ID: {}", todo.id)));
    window
        .read_with(visual, |shell, cx| {
            assert_eq!(shell.workspace.active, Some(active));
            assert!(!shell.app_view_open());
            assert_eq!(shell.sessions[&active].read(cx).summary.cwd, project);
        })
        .unwrap();
    // Nothing was sent automatically: the prompt waits in the composer.
    assert!(
        !locked(&store)
            .unwrap()
            .sessions()
            .unwrap()
            .into_iter()
            .find(|session| session.id == new_id)
            .unwrap()
            .has_messages
    );

    // Reopening the board shows the linked thread and opens it back.
    window
        .update(visual, |shell, window, cx| shell.open_todos(window, cx))
        .unwrap();
    settle(visual);
    let card = card_point(visual, "todo-lane-in_progress");
    visual.simulate_click(card, Default::default());
    settle(visual);
    assert!(visual.debug_bounds("todo-detail-linked-title").is_some());
    let open = visual.debug_bounds("todo-detail-open-thread").unwrap();
    visual.simulate_click(open.center(), Default::default());
    settle(visual);
    window
        .read_with(visual, |shell, _| {
            assert_eq!(shell.workspace.active, Some(new_id));
            assert!(!shell.app_view_open());
        })
        .unwrap();
}
