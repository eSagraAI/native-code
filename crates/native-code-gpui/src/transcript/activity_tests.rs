//! What a turn's work looks like in the chat: routine steps and background
//! jobs stay out of the way, connected apps and failures do not.
use super::activity_row::{Seat, seat};
use super::*;
use gpui::{Pixels, TestAppContext, VisualTestContext, WindowBounds, WindowOptions, point, size};
use native_code_core::transcript::Interjection;

const CHECK_OK: &str = "<system-notice>\nBackground job cargo-check (cargo check -p app) has completed.\nResume your work using the result below.\n    Finished `dev` profile in 1.24s\n\nexit=0\n</system-notice>";
const TEST_FAILED: &str = "<system-notice>\nBackground job cargo-test (cargo test -p app) has completed.\nResume your work using the result below.\n   Compiling app\nerror[E0425]: cannot find value `x` in this scope\n\nexit=101\n</system-notice>";
const TEST_RUNNING: &str = "<system-notice>\nBackground job cargo-test (cargo test -p app) is still running. Its output matched /error|FAILED/:\nrunning 4 tests\n</system-notice>";

fn row(role: &str, text: impl Into<String>) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    }
}
fn job(text: &str) -> Row {
    note("async-result", text)
}
fn note(kind: &str, text: &str) -> Row {
    let note = Interjection {
        text: text.into(),
        custom_type: kind.into(),
        severity: None,
    };
    row("interjection", serde_json::to_string(&note).unwrap())
}
fn call(name: &str, input: serde_json::Value, state: ToolState, output: &str) -> Row {
    let mut call = ToolCall::new(name, name);
    call.input = input.to_string();
    call.output = output.into();
    call.state = state;
    row("tool", serde_json::to_string(&call).unwrap())
}
fn read(state: ToolState) -> Row {
    call(
        "Read",
        serde_json::json!({"file_path": "src/main.rs"}),
        state,
        "",
    )
}
fn app(slug: &str, state: ToolState, output: &str) -> Row {
    call(
        "connectors_execute",
        serde_json::json!({"tool_slug": slug, "arguments": {"query": "invoice"}}),
        state,
        output,
    )
}

fn open(cx: &mut TestAppContext, bot: bool, rows: Vec<Row>) -> gpui::WindowHandle<TranscriptView> {
    cx.update(|cx| cx.set_reduce_motion(true));
    let window = cx.update(|cx| {
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(900.), px(1000.)),
                ))),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| {
                    let mut view = TranscriptView::new();
                    if bot {
                        view.bot_mode("cat", 0xe86b5f, "BotCat");
                    }
                    view
                })
            },
        )
        .unwrap()
    });
    window
        .update(cx, |view, _, cx| {
            view.smooth_reveal = false;
            view.visible = true;
            view.patch(0, rows, cx);
        })
        .unwrap();
    render(window, cx);
    window
}
fn render(window: gpui::WindowHandle<TranscriptView>, cx: &mut TestAppContext) {
    window.update(cx, |_, _, cx| cx.notify()).unwrap();
    cx.refresh().unwrap();
    cx.run_until_parked();
}
fn bounds(visual: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
    visual.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
}
#[track_caller]
fn click(visual: &mut VisualTestContext, selector: &str) {
    let target = bounds(visual, selector).unwrap_or_else(|| panic!("{selector} is not shown"));
    visual.simulate_click(target.center(), Default::default());
    visual.run_until_parked();
}
/// The kinds of row on screen, in order.
fn shown(window: gpui::WindowHandle<TranscriptView>, cx: &mut TestAppContext) -> Vec<String> {
    window
        .update(cx, |view, _, _| {
            view.rows
                .iter()
                .filter_map(|row| match &row.body {
                    Body::Connector(run) => Some(format!("app:{}", run.app().app_name)),
                    Body::Job { superseded, .. } => Some(if *superseded {
                        "job:old".into()
                    } else {
                        "job".into()
                    }),
                    Body::Tool { .. } => Some("tool".into()),
                    Body::Phase { .. } => Some("phase".into()),
                    Body::WorkLine { failed, .. } => Some(format!("work:{failed}")),
                    Body::Reasoning => Some("thought".into()),
                    Body::Activity { .. } => Some("activity".into()),
                    _ => None,
                })
                .collect()
        })
        .unwrap()
}

#[gpui::test]
fn a_settled_turn_keeps_its_apps_and_folds_the_rest(cx: &mut TestAppContext) {
    let window = open(
        cx,
        false,
        vec![
            row("user", "Did Marta answer?"),
            read(ToolState::Completed),
            app(
                "GMAIL_FETCH_EMAILS",
                ToolState::Completed,
                r#"{"message":"2 mails"}"#,
            ),
            read(ToolState::Failed),
            job(CHECK_OK),
            app("SLACK_SEND_MESSAGE", ToolState::Completed, "{}"),
            app("GMAIL_SEND_EMAIL", ToolState::Completed, "{}"),
            row("assistant", "Marta answered."),
        ],
    );
    // One row per app, in the order they came up; the failed read is counted.
    assert_eq!(shown(window, cx), ["work:1", "app:Gmail", "app:Slack"]);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(bounds(visual, "connector-state-2-completed").is_some());
    assert!(bounds(visual, "work-failed").is_some());
    // Neighbours share one surface: no gap, same edges.
    let gmail = bounds(visual, "connector-surface-2").unwrap();
    let slack = bounds(visual, "connector-surface-5").unwrap();
    assert_eq!(gmail.bottom(), slack.top());
    assert_eq!((gmail.left(), gmail.right()), (slack.left(), slack.right()));

    // Unfolded, the turn tells the same story in order, on its rail.
    window
        .update(cx, |view, _, cx| {
            view.work_folds.insert(1, true);
            view.rebuild(0, cx);
        })
        .unwrap();
    render(window, cx);
    assert_eq!(
        shown(window, cx),
        [
            "work:0",
            "phase",
            "app:Gmail",
            "phase",
            "app:Slack",
            "app:Gmail"
        ]
    );
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(bounds(visual, "connector-surface-2").is_none());
    assert!(bounds(visual, "connector-row-2").is_some());
}

#[gpui::test]
fn a_failed_app_says_why_and_opens_its_detail_from_the_keyboard(cx: &mut TestAppContext) {
    let window = open(
        cx,
        false,
        vec![
            row("user", "Tell the team"),
            app(
                "SLACK_SEND_MESSAGE",
                ToolState::Failed,
                r#"{"ok":false,"error":"channel_not_found"}"#,
            ),
            row("assistant", "I couldn't."),
        ],
    );
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(bounds(visual, "connector-state-1-failed").is_some());
    assert!(bounds(visual, "connector-note-1").is_some());
    assert!(bounds(visual, "connector-detail-1").is_none());

    // The first tab stop is the turn's own line, the second is the app.
    let mut opened = false;
    for _ in 0..4 {
        visual.update(|window, cx| window.focus_next(cx));
        visual.run_until_parked();
        visual.simulate_keystrokes("enter");
        visual.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        visual.run_until_parked();
        if bounds(visual, "connector-detail-1").is_some() {
            opened = true;
            break;
        }
    }
    assert!(opened, "the row opens with Tab and Enter");
    assert!(bounds(visual, "connector-request-1-0").is_some());
    assert!(bounds(visual, "connector-result-1-0").is_some());

    click(visual, "connector-copy-1");
    let copied = visual
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap();
    assert!(copied.contains("SLACK_SEND_MESSAGE") && copied.contains("channel_not_found"));
    click(visual, "connector-row-1");
    assert!(bounds(visual, "connector-detail-1").is_none());
}

#[gpui::test]
fn a_running_app_settles_in_place(cx: &mut TestAppContext) {
    let window = open(cx, false, vec![row("user", "Check mail")]);
    window
        .update(cx, |view, _, cx| {
            view.streaming(true, cx);
            view.patch(
                1,
                vec![app("GMAIL_FETCH_EMAILS", ToolState::Running, "")],
                cx,
            );
        })
        .unwrap();
    render(window, cx);
    let running = {
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        assert!(bounds(visual, "connector-state-1-running").is_some());
        bounds(visual, "connector-row-1").unwrap()
    };
    window
        .update(cx, |view, _, cx| {
            view.patch(
                1,
                vec![app("GMAIL_FETCH_EMAILS", ToolState::Completed, "{}")],
                cx,
            );
        })
        .unwrap();
    render(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(bounds(visual, "connector-state-1-completed").is_some());
    assert_eq!(
        bounds(visual, "connector-row-1").unwrap(),
        running,
        "finishing does not move the row"
    );
}

#[gpui::test]
fn background_jobs_fold_away_unless_they_failed(cx: &mut TestAppContext) {
    let window = open(
        cx,
        false,
        vec![
            row("user", "Run the checks"),
            note("async-notify", TEST_RUNNING),
            job(CHECK_OK),
            job(TEST_FAILED),
            row("assistant", "The tests don't compile."),
        ],
    );
    assert_eq!(shown(window, cx), ["work:0", "job"]);
    {
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        assert!(bounds(visual, "job-state-3-failed").is_some());
        assert!(bounds(visual, "job-note-3").is_some());
        assert!(bounds(visual, "job-detail-3").is_none());
        click(visual, "job-row-3");
        assert!(bounds(visual, "job-command-text-3").is_some());
        assert!(bounds(visual, "job-output-text-3").is_some());
        assert!(
            bounds(visual, "job-detail-3").unwrap().size.height <= px(260.),
            "output scrolls instead of flooding the chat"
        );
    }
    // The routine ones wait in a closed phase; the early report of the failed
    // job is history there, not a second alarm.
    window
        .update(cx, |view, _, cx| {
            view.work_folds.insert(1, true);
            view.rebuild(0, cx);
        })
        .unwrap();
    assert_eq!(shown(window, cx), ["work:0", "phase", "job"]);
    window
        .update(cx, |view, _, cx| {
            view.phases.insert(1, true);
            view.rebuild(0, cx);
        })
        .unwrap();
    assert_eq!(
        shown(window, cx),
        ["work:0", "phase", "job:old", "job", "job"]
    );
}

#[gpui::test]
fn a_job_that_passes_later_in_the_turn_stops_alarming(cx: &mut TestAppContext) {
    let window = open(cx, false, vec![row("user", "Run the tests")]);
    window
        .update(cx, |view, _, cx| {
            view.streaming(true, cx);
            view.patch(
                1,
                vec![job(TEST_FAILED), row("assistant", "Fixing it.")],
                cx,
            );
        })
        .unwrap();
    assert_eq!(
        shown(window, cx).iter().filter(|row| *row == "job").count(),
        1
    );
    window
        .update(cx, |view, _, cx| {
            view.patch(3, vec![job(&TEST_FAILED.replace("exit=101", "exit=0"))], cx);
        })
        .unwrap();
    assert!(!shown(window, cx).contains(&"job".to_owned()));
}

#[gpui::test]
fn opening_a_recent_job_unfolds_what_holds_it(cx: &mut TestAppContext) {
    let window = open(
        cx,
        false,
        vec![
            row("user", "Run the checks"),
            read(ToolState::Completed),
            job(CHECK_OK),
            row("assistant", "All good."),
        ],
    );
    assert_eq!(shown(window, cx), ["work:0"]);
    window
        .update(cx, |view, _, cx| view.open_notice_detail(2, cx))
        .unwrap();
    render(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(bounds(visual, "job-detail-2").is_some());
}

#[gpui::test]
fn live_routine_work_is_one_line_until_the_reader_wants_its_steps(cx: &mut TestAppContext) {
    let window = open(cx, false, vec![row("user", "Look around")]);
    window
        .update(cx, |view, _, cx| {
            view.streaming(true, cx);
            view.patch(
                1,
                vec![
                    read(ToolState::Completed),
                    read(ToolState::Completed),
                    read(ToolState::Running),
                ],
                cx,
            );
        })
        .unwrap();
    let steps = |rows: Vec<String>| rows.iter().filter(|row| *row == "tool").count();
    assert_eq!(steps(shown(window, cx)), 0);
    window
        .update(cx, |view, _, cx| {
            view.apply_preferences(
                &crate::settings::Preferences {
                    show_live_steps: true,
                    ..Default::default()
                },
                cx,
            );
        })
        .unwrap();
    assert_eq!(steps(shown(window, cx)), 3);
}

#[gpui::test]
fn a_bot_shows_its_apps_and_failed_jobs_beside_its_reply(cx: &mut TestAppContext) {
    let window = open(
        cx,
        true,
        vec![
            row("user", "Check mail"),
            read(ToolState::Completed),
            app("GMAIL_FETCH_EMAILS", ToolState::Completed, "{}"),
            job(CHECK_OK),
            job(TEST_FAILED),
            app("GMAIL_SEND_EMAIL", ToolState::Completed, "{}"),
            row("assistant", "Done."),
        ],
    );
    let rows = shown(window, cx);
    assert_eq!(
        rows.iter().filter(|row| *row == "app:Gmail").count(),
        1,
        "{rows:?}"
    );
    assert_eq!(
        rows.iter().filter(|row| *row == "job").count(),
        1,
        "{rows:?}"
    );
    assert!(!rows.contains(&"tool".to_owned()), "{rows:?}");

    // A routine job opens inside the Bot's activity.
    window
        .update(cx, |view, _, cx| view.open_notice_detail(3, cx))
        .unwrap();
    render(window, cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(bounds(visual, "bot-activity-panel-1").is_some());

    // With Bot activity off, its apps go with it; the failure does not.
    window
        .update(cx, |view, _, cx| {
            view.apply_preferences(
                &crate::settings::Preferences {
                    show_bot_activity: false,
                    ..Default::default()
                },
                cx,
            );
        })
        .unwrap();
    let rows = shown(window, cx);
    assert!(!rows.contains(&"app:Gmail".to_owned()), "{rows:?}");
    assert!(rows.contains(&"job".to_owned()), "{rows:?}");
}

#[gpui::test]
fn notes_people_write_stay_readable_and_clamp_when_long(cx: &mut TestAppContext) {
    let window = open(
        cx,
        false,
        vec![
            row("user", "Go"),
            note("custom", "Plain note stays as written."),
            note("custom", &"A long note that clamps. ".repeat(30)),
        ],
    );
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    assert!(bounds(visual, "note-body-1").is_some());
    assert!(bounds(visual, "note-expand-1").is_none());
    let clamped = bounds(visual, "note-body-2").unwrap();
    click(visual, "note-expand-2");
    let whole = bounds(visual, "note-body-2").unwrap();
    assert!(whole.size.height > clamped.size.height);
}

#[gpui::test]
fn seats_join_neighbours_and_drop_the_surface_on_a_rail(cx: &mut TestAppContext) {
    let window = open(
        cx,
        false,
        vec![
            row("user", "Go"),
            app("GMAIL_FETCH_EMAILS", ToolState::Completed, "{}"),
            app("SLACK_SEND_MESSAGE", ToolState::Completed, "{}"),
            job(TEST_FAILED),
            row("assistant", "Done."),
        ],
    );
    window
        .update(cx, |view, _, _| {
            let seats: Vec<Seat> = (0..view.rows.len())
                .filter(|&ix| matches!(view.rows[ix].body, Body::Connector(_) | Body::Job { .. }))
                .map(|ix| seat(&view.rows, ix, false))
                .collect();
            let at = |first, last| Seat::Surface { first, last };
            assert_eq!(seats, [at(true, false), at(false, false), at(false, true)]);
        })
        .unwrap();
}
