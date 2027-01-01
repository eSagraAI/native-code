//! "Needs you" end to end: a request raised where the app raises them reaches
//! the board, the rail badge and the view, and answering it there reaches
//! whoever asked.
use super::*;
use crate::shell::tests::window;
use gpui::{TestAppContext, VisualTestContext};
use native_code_core::{
    agent::{Approval, Control, Decision},
    needs_you::{Kind, Source},
};
use serde_json::json;
use std::sync::mpsc::Receiver;

fn bind(cx: &mut TestAppContext) {
    cx.update(|cx| {
        crate::shell::bind_keys(cx);
        crate::input::bind(cx);
        crate::popover::bind(cx);
    });
}

fn approval(id: &str) -> Approval {
    Approval {
        id: id.into(),
        title: "Run a command?".into(),
        detail: "git push origin topic".into(),
        can_remember: true,
    }
}

fn seed(
    shell: &mut Shell,
    session: i64,
    approvals: Vec<Approval>,
    cx: &mut Context<Shell>,
) -> Receiver<Control> {
    let received = shell.sessions[&session].update(cx, |chat, cx| {
        chat.seed_provider_requests(approvals, Vec::new(), cx)
    });
    shell.refresh_needs_you(cx);
    received
}

fn selector(prefix: &str, id: &str) -> &'static str {
    Box::leak(format!("{prefix}{id}").into_boxed_str())
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing {selector}"));
    visual.simulate_click(bounds.center(), Default::default());
    visual.run_until_parked();
    visual.refresh().unwrap();
}

#[gpui::test]
fn an_approval_is_listed_counted_and_allowed_from_the_inbox(cx: &mut TestAppContext) {
    let _guard = crate::conversation::interaction::INTERACT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    bind(cx);
    let (window, session, _) = window(cx);
    let received = window
        .update(cx, |shell, _, cx| {
            seed(shell, session, vec![approval("needs-you-allow-1")], cx)
        })
        .unwrap();
    let id = format!("provider:{session}:needs-you-allow-1");
    window
        .update(cx, |shell, _, _| {
            let item = shell.needs_you.board.get(&id).expect("the approval");
            assert_eq!((item.kind, item.source), (Kind::Approval, Source::Provider));
            assert!(shell.needs_you_count() >= 1);
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("icon-rail-needs-you-count").is_some());
    click(visual, "icon-rail-needs-you");
    assert!(visual.debug_bounds("needs-you").is_some());
    click(visual, selector("needs-you-row-", &id));
    click(visual, "needs-you-allow");
    let control = received.try_recv().expect("the provider hears the answer");
    assert_eq!(control.id, "needs-you-allow-1");
    assert!(matches!(control.decision, Decision::Allow));
    window
        .update(visual, |shell, _, _| {
            assert!(shell.needs_you.board.get(&id).is_none());
        })
        .unwrap();
    assert!(
        visual
            .debug_bounds(selector("needs-you-row-", &id))
            .is_none()
    );
}

#[gpui::test]
fn the_keyboard_opens_the_inbox_and_denies(cx: &mut TestAppContext) {
    let _guard = crate::conversation::interaction::INTERACT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    bind(cx);
    let (window, session, _) = window(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.simulate_keystrokes("secondary-shift-i");
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("needs-you").is_some());
    let received = window
        .update(visual, |shell, _, cx| {
            seed(shell, session, vec![approval("needs-you-deny-1")], cx)
        })
        .unwrap();
    visual.run_until_parked();
    visual.refresh().unwrap();
    visual.simulate_keystrokes("d");
    visual.run_until_parked();
    let control = received.try_recv().expect("the provider hears the answer");
    assert!(matches!(control.decision, Decision::Deny));
    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    window
        .update(visual, |shell, _, _| {
            assert_ne!(shell.active_app_view, Some(app_views::AppView::NeedsYou));
        })
        .unwrap();
}

#[gpui::test]
fn a_bot_sees_its_own_requests_but_not_another_bots(cx: &mut TestAppContext) {
    let _guard = crate::conversation::interaction::INTERACT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    bind(cx);
    let (window, session, _) = window(cx);
    window
        .update(cx, |shell, _, cx| {
            let _received = seed(shell, session, vec![approval("needs-you-bot-1")], cx);
            let id = format!("provider:{session}:needs-you-bot-1");
            let mut item = shell.needs_you.board.get(&id).unwrap().clone();
            item.origin.project = "a project no Bot works on".into();
            let bots = shell.bots.clone().unwrap();
            bots.update(cx, |bots, _| {
                for habit in [9_001, 9_002] {
                    let bot = bots.roster.create(Vec::new()).id.clone();
                    bots.roster.get_mut(&bot).unwrap().habit_sessions = vec![habit];
                }
                let owner = bots.roster.owner_of_session(9_001).unwrap();
                item.origin.bot = Some(native_code_core::needs_you::BotRef {
                    id: owner.id.clone(),
                    name: owner.name.clone(),
                });
                assert_eq!(bots.needs_you_visible_to(9_001, &item), Some(true));
                assert_eq!(bots.needs_you_visible_to(9_002, &item), Some(false));
            });
        })
        .unwrap();
}

#[gpui::test]
fn agents_may_only_deny_until_the_user_lets_them_answer(cx: &mut TestAppContext) {
    let _guard = crate::conversation::interaction::INTERACT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    bind(cx);
    let (window, session, other) = window(cx);
    let received = window
        .update(cx, |shell, _, cx| {
            shell.ensure_session(other, cx);
            seed(shell, session, vec![approval("needs-you-grant-1")], cx)
        })
        .unwrap();
    let id = format!("provider:{session}:needs-you-grant-1");
    let mine = |value: &serde_json::Value| {
        value["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == id.as_str())
            .cloned()
    };
    window
        .update(cx, |shell, _, cx| {
            let listed = shell
                .needs_you_api(0, "inbox.list", &json!({}), cx)
                .unwrap();
            let item = mine(&listed).expect("an external client sees it");
            assert_eq!(item["actions"], json!(["deny"]));
            assert_eq!(item["kind"], "approval");
            // A thread of another project does not.
            let listed = shell
                .needs_you_api(other, "inbox.list", &json!({}), cx)
                .unwrap();
            assert!(mine(&listed).is_none());
            let allow = json!({"id": id, "action": "allow"});
            assert!(
                shell
                    .needs_you_api(other, "inbox.resolve", &allow, cx)
                    .is_err()
            );
            let error = shell
                .needs_you_api(0, "inbox.resolve", &allow, cx)
                .unwrap_err();
            assert!(error.contains("Settings"), "{error}");
            // The session asking never answers itself, grant or not.
            shell.workspace.preferences.inbox_agent_grants = true;
            assert!(
                shell
                    .needs_you_api(session, "inbox.resolve", &allow, cx)
                    .is_err()
            );
            assert!(
                shell
                    .needs_you_api(
                        0,
                        "inbox.resolve",
                        &json!({"id": id, "action": "allow_session"}),
                        cx
                    )
                    .is_err()
            );
        })
        .unwrap();
    assert!(received.try_recv().is_err(), "nothing was sent yet");
    window
        .update(cx, |shell, _, cx| {
            let done = shell
                .needs_you_api(
                    0,
                    "inbox.resolve",
                    &json!({"id": id, "action": "allow"}),
                    cx,
                )
                .unwrap();
            assert_eq!(done["resolved"], true);
        })
        .unwrap();
    assert!(matches!(
        received.try_recv().unwrap().decision,
        Decision::Allow
    ));
}

/// Sessions far from the ones other tests use: the `ask_user` broker is one
/// per process and lists every test's requests.
fn isolated_session(shell: &mut Shell, cx: &mut Context<Shell>) -> i64 {
    let summary = {
        let store = locked(&shell.store).unwrap();
        loop {
            let summary = store.create("codex", "/work/native-code").unwrap();
            if summary.id >= 6_000 {
                break summary;
            }
        }
    };
    let id = summary.id;
    shell.add(summary, cx);
    shell.ensure_session(id, cx);
    id
}

#[gpui::test]
fn an_ask_user_request_is_answered_from_outside_its_chat(cx: &mut TestAppContext) {
    use native_code_core::interact::{AskInput, AskItem, AskKind, ask_service};
    let _guard = crate::conversation::interaction::INTERACT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    bind(cx);
    let (window, _, _) = window(cx);
    let session = window
        .update(cx, |shell, _, cx| isolated_session(shell, cx))
        .unwrap();
    let input = AskInput {
        title: "Release channel".into(),
        description: "Which channel should this go to?".into(),
        items: vec![AskItem {
            id: "channel".into(),
            prompt: "Channel?".into(),
            description: String::new(),
            kind: AskKind::Text,
            multiple: false,
            allow_custom: true,
            required: true,
            placeholder: None,
            options: Vec::new(),
        }],
    };
    let worker = std::thread::spawn(move || {
        ask_service().ask(session, input, std::time::Duration::from_secs(20))
    });
    for _ in 0..600 {
        if ask_service()
            .pending_requests()
            .iter()
            .any(|request| request.session == session)
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let id = window
        .update(cx, |shell, window, cx| {
            shell.open_needs_you(window, cx);
            let item = shell
                .needs_you
                .board
                .items()
                .iter()
                .find(|item| item.origin.session == session)
                .expect("the question is listed")
                .clone();
            assert_eq!((item.kind, item.source), (Kind::Question, Source::AskUser));
            assert_eq!(item.title, "Release channel");
            item.id
        })
        .unwrap();
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.refresh().unwrap();
    click(visual, selector("needs-you-row-", &id));
    assert!(
        visual.debug_bounds("interaction-card").is_some(),
        "the question is answered with the same card as in its chat"
    );
    window
        .update(visual, |shell, _, cx| {
            shell.workspace.preferences.inbox_agent_grants = true;
            shell
                .needs_you_api(
                    0,
                    "inbox.resolve",
                    &json!({"id": id, "action": "answer", "answers": "beta"}),
                    cx,
                )
                .unwrap();
            assert!(shell.needs_you.board.get(&id).is_none());
        })
        .unwrap();
    let decision = worker.join().unwrap().unwrap();
    assert!(
        format!("{decision:?}").contains("beta"),
        "the agent receives the answer: {decision:?}"
    );
}

#[gpui::test]
fn an_empty_inbox_shows_its_quiet_placeholder(cx: &mut TestAppContext) {
    let _guard = crate::conversation::interaction::INTERACT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    bind(cx);
    let (window, _session, _) = window(cx);
    let visual = &mut VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    visual.simulate_keystrokes("secondary-shift-i");
    visual.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("needs-you").is_some());
    assert!(visual.debug_bounds("needs-you-empty").is_some());
    assert!(visual.debug_bounds("needs-you-list").is_none());
    let empty = visual.debug_bounds("needs-you-empty").unwrap();
    assert!(empty.size.width > px(0.) && empty.size.height > px(100.));
}
