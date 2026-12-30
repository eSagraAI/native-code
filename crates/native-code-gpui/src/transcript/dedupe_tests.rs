//! One card per launched thread and per run of web searches, whatever a steer,
//! a background job or folded prose puts between them.
use super::*;
use gpui::{Pixels, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, size};
use native_code_core::transcript::Interjection;

const JOB_DONE: &str = "<system-notice>\nBackground job cargo-fmt (cargo fmt --all) has completed.\nResume your work using the result below.\nexit=0\n</system-notice>";

fn row(role: &str, text: impl Into<String>) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    }
}
fn job() -> Row {
    let note = Interjection {
        text: JOB_DONE.into(),
        custom_type: "async-result".into(),
        severity: None,
    };
    row("interjection", serde_json::to_string(&note).unwrap())
}
fn call(id: &str, name: &str, input: serde_json::Value, state: ToolState, output: &str) -> Row {
    let mut call = ToolCall::new(id, name);
    call.input = input.to_string();
    call.output = output.into();
    call.state = state;
    row("tool", serde_json::to_string(&call).unwrap())
}
fn app_call(action: &str, session: i64) -> Row {
    call(
        action,
        "bash",
        serde_json::json!({"command": format!("native-code app {action} --input payload.json")}),
        ToolState::Completed,
        &format!(
            r#"{{"ok":true,"result":{{"sessionId":{session},"accepted":true,"submitted":true}}}}"#
        ),
    )
}
fn search_page(id: &str, query: &str, offset: usize, state: ToolState) -> Row {
    let output = if state == ToolState::Completed {
        serde_json::json!({"query": query, "provider": "duckduckgo", "results": [
            {"title": format!("{query} one"), "url": "https://example.com/1", "snippet": "One", "position": 1},
            {"title": format!("{query} two"), "url": "https://example.com/2", "snippet": "Two", "position": 2}
        ]})
        .to_string()
    } else {
        String::new()
    };
    call(
        id,
        "web_search",
        serde_json::json!({"query": query, "offset": offset}),
        state,
        &output,
    )
}
fn search(id: &str, query: &str) -> Row {
    search_page(id, query, 0, ToolState::Completed)
}
fn working(started_at: u64) -> LaunchView {
    LaunchView {
        title: "Performance: remaining audit checklist".into(),
        state: "working",
        harness: "codex".into(),
        cwd: "/work/native-code".into(),
        model: "gpt-6".into(),
        started_at: Some(started_at),
        bot_name: Some("Leader".into()),
        ..Default::default()
    }
}

fn open(cx: &mut TestAppContext, bot: bool, rows: Vec<Row>) -> gpui::WindowHandle<TranscriptView> {
    cx.update(|cx| cx.set_reduce_motion(true));
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(900.), px(1400.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| {
                    let mut view = TranscriptView::new();
                    if bot {
                        view.bot_mode("cat", 0xe86b5f, "Leader");
                    }
                    view.smooth_reveal = false;
                    view.visible = true;
                    view
                })
            },
        )
        .unwrap()
    });
    update(window, cx, |view, cx| view.patch(0, rows, cx));
    window
}
fn update(
    window: gpui::WindowHandle<TranscriptView>,
    cx: &mut TestAppContext,
    change: impl FnOnce(&mut TranscriptView, &mut Context<TranscriptView>),
) {
    window.update(cx, |view, _, cx| change(view, cx)).unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
}
fn bounds(visual: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    visual.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
}
/// The search cards on screen: their first row and how many calls each holds.
fn search_cards(
    window: gpui::WindowHandle<TranscriptView>,
    cx: &mut TestAppContext,
) -> Vec<(usize, usize)> {
    window
        .update(cx, |view, _, _| {
            view.rows
                .iter()
                .filter_map(|row| match &row.body {
                    Body::Tool {
                        call, web_group, ..
                    } if call.web_step() == Some(WebStep::Search) => {
                        Some((row.key.0, web_group.as_ref().map_or(1, |group| group.total)))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap()
}
/// The row a thread's card sits on, which says whether it moved.
fn launch_key(
    window: gpui::WindowHandle<TranscriptView>,
    cx: &mut TestAppContext,
) -> (usize, usize) {
    window
        .update(cx, |view, _, _| {
            view.rows
                .iter()
                .find(|row| matches!(row.body, Body::Launch(7)))
                .unwrap()
                .key
        })
        .unwrap()
}
fn launch_cards(window: gpui::WindowHandle<TranscriptView>, cx: &mut TestAppContext) -> usize {
    window
        .update(cx, |view, _, _| view.launch_card_count(7))
        .unwrap()
}

#[gpui::test]
fn steering_a_started_thread_updates_its_card_instead_of_adding_one(cx: &mut TestAppContext) {
    for bot in [true, false] {
        let window = open(
            cx,
            bot,
            vec![
                row("user", "Start a thread for the audit"),
                app_call("sessions.start", 7),
                row("assistant", "Started."),
            ],
        );
        update(window, cx, |view, cx| {
            view.set_launches(HashMap::from([(7, working(1))]), cx)
        });
        assert_eq!(launch_cards(window, cx), 1, "bot: {bot}");
        let first = launch_key(window, cx);

        // The user steers and the agent follows the same thread up, twice.
        update(window, cx, |view, cx| {
            view.streaming(true, cx);
            view.patch(
                3,
                vec![
                    row("user", "Leave item 12 for later"),
                    app_call("sessions.send", 7),
                ],
                cx,
            );
        });
        assert_eq!(launch_cards(window, cx), 1, "live, bot: {bot}");
        update(window, cx, |view, cx| {
            view.patch(
                5,
                vec![
                    row("assistant", "Told it."),
                    row("user", "And ask for a summary"),
                    app_call("sessions.send", 7),
                    row("assistant", "Asked."),
                ],
                cx,
            );
            view.streaming(false, cx);
        });
        assert_eq!(launch_cards(window, cx), 1, "settled, bot: {bot}");

        // The one card stays where it was and takes the thread's new state.
        update(window, cx, |view, cx| {
            let done = LaunchView {
                state: "done",
                duration_ms: Some(4_200),
                ..working(1)
            };
            view.set_launches(HashMap::from([(7, done)]), cx);
        });
        assert_eq!(launch_cards(window, cx), 1);
        assert_eq!(launch_key(window, cx), first);
        update(window, cx, |view, cx| {
            let card = view.rows.iter().position(|row| row.key == first).unwrap();
            view.scroll_to_row(card, cx);
        });
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        assert!(bounds(visual, "bot-launch-state-7-completed").is_some());
        assert!(bounds(visual, "bot-launch-state-7-running").is_none());

        // Reloading the saved chat keeps it to one as well.
        update(window, cx, |view, cx| {
            let rows = view.source_rows().to_vec();
            view.patch(0, rows, cx);
        });
        assert_eq!(launch_cards(window, cx), 1, "reloaded, bot: {bot}");
    }
}

#[gpui::test]
fn two_threads_keep_a_card_each(cx: &mut TestAppContext) {
    let window = open(
        cx,
        true,
        vec![
            row("user", "Start two"),
            app_call("sessions.start", 7),
            app_call("sessions.start", 8),
            row("assistant", "Both started."),
        ],
    );
    let ids = window.update(cx, |view, _, _| view.launch_ids()).unwrap();
    assert_eq!(ids, [7, 8]);
}

#[gpui::test]
fn searches_at_once_share_one_card_from_the_first_frame(cx: &mut TestAppContext) {
    for bot in [true, false] {
        let window = open(cx, bot, vec![row("user", "Look it up")]);
        update(window, cx, |view, cx| {
            view.streaming(true, cx);
            view.patch(
                1,
                vec![
                    search_page("a", "rust gui", 0, ToolState::Running),
                    search_page("b", "rust wasm", 0, ToolState::Running),
                ],
                cx,
            );
        });
        assert_eq!(search_cards(window, cx), [(1, 2)], "bot: {bot}");
        // Results land in the same card, in whatever order they come back.
        update(window, cx, |view, cx| {
            view.patch(2, vec![search("b", "rust wasm")], cx);
        });
        assert_eq!(search_cards(window, cx), [(1, 2)]);
        update(window, cx, |view, cx| {
            view.patch(
                1,
                vec![search("a", "rust gui"), search("b", "rust wasm")],
                cx,
            );
        });
        assert_eq!(search_cards(window, cx), [(1, 2)]);
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        assert!(bounds(visual, "web-group-running-1").is_none());
    }
}

#[gpui::test]
fn a_job_result_between_searches_does_not_split_them(cx: &mut TestAppContext) {
    for bot in [true, false] {
        let window = open(
            cx,
            bot,
            vec![
                row("user", "Look it up"),
                search("a", "rust gui"),
                job(),
                search("b", "rust wasm"),
                row("assistant", "Done."),
            ],
        );
        assert_eq!(search_cards(window, cx), [(1, 2)], "bot: {bot}");
    }
}

#[gpui::test]
fn prose_splits_searches_only_while_it_can_be_read(cx: &mut TestAppContext) {
    let window = open(cx, false, vec![row("user", "Look it up")]);
    update(window, cx, |view, cx| {
        view.streaming(true, cx);
        view.patch(
            1,
            vec![
                search("a", "rust gui"),
                row("assistant", "Now the other half."),
                search("b", "rust wasm"),
            ],
            cx,
        );
    });
    assert_eq!(search_cards(window, cx), [(1, 1), (3, 1)]);
    // The answer folds that prose away, which leaves the two cards touching.
    update(window, cx, |view, cx| {
        view.patch(4, vec![row("assistant", "Here is what I found.")], cx);
        view.streaming(false, cx);
    });
    assert_eq!(search_cards(window, cx), [(1, 2)]);
    // Unfolding the work brings the prose back, and the split with it.
    update(window, cx, |view, cx| {
        view.work_folds.insert(1, true);
        view.rebuild(1, cx);
    });
    assert_eq!(search_cards(window, cx), [(1, 1), (3, 1)]);
}

#[gpui::test]
fn a_bots_hidden_prose_does_not_split_searches(cx: &mut TestAppContext) {
    let window = open(
        cx,
        true,
        vec![
            row("user", "Look it up"),
            row("assistant", "On it."),
            search("a", "rust gui"),
            row("assistant", "Now the other half."),
            search("b", "rust wasm"),
            row("assistant", "Here is what I found."),
        ],
    );
    assert_eq!(search_cards(window, cx), [(2, 2)]);
}

#[gpui::test]
fn asking_the_same_again_in_a_turn_counts_on_the_first_card(cx: &mut TestAppContext) {
    let window = open(cx, false, vec![row("user", "Look it up")]);
    update(window, cx, |view, cx| {
        view.streaming(true, cx);
        view.patch(
            1,
            vec![
                search("a", "rust gui"),
                row("assistant", "Let me check that again."),
                search_page("b", " rust  gui ", 0, ToolState::Running),
            ],
            cx,
        );
    });
    assert_eq!(search_cards(window, cx), [(1, 2)]);
    {
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        assert!(bounds(visual, "web-group-running-1").is_some());
    }
    update(window, cx, |view, cx| {
        view.patch(3, vec![search("b", "rust gui")], cx);
    });
    assert_eq!(search_cards(window, cx), [(1, 2)]);
    // The next question starts over: the same words there are a new search.
    update(window, cx, |view, cx| {
        view.patch(
            4,
            vec![
                row("assistant", "Same results."),
                row("user", "Once more"),
                search("c", "rust gui"),
            ],
            cx,
        );
    });
    assert_eq!(search_cards(window, cx), [(1, 2), (6, 1)]);
}

#[gpui::test]
fn another_page_of_results_is_a_search_of_its_own(cx: &mut TestAppContext) {
    let window = open(
        cx,
        false,
        vec![
            row("user", "Look it up"),
            search("a", "rust gui"),
            search_page("b", "rust gui", 10, ToolState::Completed),
            row("assistant", "Done."),
        ],
    );
    assert_eq!(search_cards(window, cx), [(1, 2)]);
    let results = window
        .update(cx, |view, _, _| {
            view.rows
                .iter()
                .find_map(|row| match &row.body {
                    Body::Tool { web_group, .. } => web_group.as_ref().map(|group| group.results),
                    _ => None,
                })
                .unwrap()
        })
        .unwrap();
    assert_eq!(results, 4, "both pages keep their results");
}
