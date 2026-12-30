use super::*;
use gpui::{TestAppContext, WindowHandle};
use native_code_core::{store::Store, transcript::attachments};
use std::sync::Mutex;

fn conversation(cx: &mut TestAppContext) -> WindowHandle<Conversation> {
    let store = Store::open(Path::new(":memory:")).unwrap();
    // Fail after saving the turn, without ever launching a real provider.
    let mut summary = store
        .create("codex", "/missing/optimistic-send-project")
        .unwrap();
    summary.provider = "fixture".into();
    cx.update(|cx| {
        input::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                let mut view = Conversation::new(summary, Arc::new(Mutex::new(store)), cx);
                view.loaded = true;
                view
            })
        })
        .unwrap()
    })
}

#[gpui::test]
fn bot_messages_steer_the_ready_provider_once_and_keep_their_send_time(cx: &mut TestAppContext) {
    let window = conversation(cx);
    let (send, receive) = std::sync::mpsc::channel();
    window
        .update(cx, |view, _, cx| {
            view.summary.provider = "codex".into();
            view.configure_bot(
                native_code_core::bot::Bot::default(),
                "/tmp".into(),
                Default::default(),
                cx,
            );
            view.busy = true;
            view.controls = Some(send);
            let message = native_code_core::bot::Message {
                id: "follow-up".into(),
                text: "is".into(),
                sent_at: Some(1234),
                internal: false,
                unattended: false,
                error: None,
                attachments: vec!["/tmp/image.png".into()],
                delegation: None,
                room: None,
                thread: None,
                mode: native_code_core::delivery::SendMode::Steer,
                delivery: native_code_core::delivery::DeliveryStatus::Queued,
                telegram: None,
            };
            assert!(
                !view.bot_dispatch(&message, cx),
                "wait for provider readiness"
            );
            view.follow_ups.ready = true;
            assert!(view.bot_dispatch(&message, cx));
            let control = receive.try_recv().unwrap();
            let Decision::Steer(steer) = control.decision else {
                panic!("expected a real steer");
            };
            assert_eq!(steer.id, message.id);
            assert_eq!(steer.text, "is");
            assert_eq!(steer.sent_at, Some(1234));
            assert_eq!(
                steer.attachments,
                vec![std::path::PathBuf::from("/tmp/image.png")]
            );
            assert!(view.busy);
            assert!(
                !view.bot_dispatch(&message, cx),
                "do not send twice while acknowledgement is pending"
            );
            assert!(receive.try_recv().is_err());
            view.bot_message_delivered(message.id.clone(), cx);
            assert!(
                !view.bot_dispatch(&message, cx),
                "an acknowledged message cannot be resent"
            );
            let second = native_code_core::bot::Message {
                id: "next".into(),
                ..message
            };
            assert!(view.bot_dispatch(&second, cx));
            view.bot_message_failed(second.id.clone(), "Could not steer".into());
            assert_eq!(
                view.bot_take_failures(),
                vec![(second.id, "Could not steer".into())]
            );
            assert!(view.bot_ui.sending.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn bot_queue_mode_and_non_steerable_harness_keep_messages_queued_visible(cx: &mut TestAppContext) {
    use native_code_core::bot::Message;
    use native_code_core::delivery::{DeliveryStatus, SendMode};
    let window = conversation(cx);
    let (send, receive) = std::sync::mpsc::channel();
    window
        .update(cx, |view, _, cx| {
            view.configure_bot(
                native_code_core::bot::Bot::default(),
                "/tmp".into(),
                Default::default(),
                cx,
            );
            view.summary.provider = "codex".into();
            view.busy = true;
            view.follow_ups.ready = true;
            view.controls = Some(send);
            let base = Message {
                id: "queue".into(),
                text: "queue this".into(),
                sent_at: Some(1),
                internal: false,
                unattended: false,
                error: None,
                attachments: Vec::new(),
                delegation: None,
                room: None,
                thread: None,
                mode: SendMode::Queue,
                delivery: DeliveryStatus::Queued,
                telegram: None,
            };
            assert!(
                !view.bot_dispatch(&base, cx),
                "queue mode never steers a live turn"
            );
            assert_eq!(view.bot_delivery_plan(&base, cx).0, DeliveryStatus::Queued);
            let steer = Message {
                id: "steer".into(),
                mode: SendMode::Steer,
                text: "steer now".into(),
                ..base.clone()
            };
            let (steered, reason) = view.bot_delivery_plan(&steer, cx);
            assert_eq!(steered, DeliveryStatus::Steered);
            assert!(reason.is_none());
            assert!(view.bot_dispatch(&steer, cx));
            let control = receive.try_recv().expect("ready provider accepts steer");
            match control.decision {
                Decision::Steer(message) => {
                    assert_eq!(message.id, "steer");
                    assert_eq!(message.text, "steer now");
                }
                _ => panic!("expected a steer decision"),
            }
            view.bot_ui.sending = None;
            view.summary.provider = "fixture".into();
            let (status, reason) = view.bot_delivery_plan(&steer, cx);
            assert_eq!(status, DeliveryStatus::Queued);
            assert!(
                reason
                    .as_deref()
                    .is_some_and(|reason| reason.contains("cannot steer")),
                "callers see why steering degraded to a queue: {reason:?}"
            );
            let unsupported = Message {
                id: "unsupported".into(),
                ..steer
            };
            assert!(
                !view.bot_dispatch(&unsupported, cx),
                "an unsupported harness queues instead of failing"
            );
            assert!(receive.try_recv().is_err());
            assert!(Conversation::bot_internal_queue_visible(&Message {
                id: "delegation".into(),
                internal: true,
                delegation: Some(Default::default()),
                ..base
            }));
        })
        .unwrap();
}

#[gpui::test]
fn send_paints_before_storage_and_keeps_one_message_after_startup_failure(cx: &mut TestAppContext) {
    for text in [
        "First message".to_owned(),
        "🙂 café\n".repeat(400),
        String::new(),
    ] {
        let window = conversation(cx);
        let attachment = std::path::PathBuf::from("/missing/optimistic-attachment.png");
        let sent_at = window
            .update(cx, |view, _, cx| {
                view.attachments.push(attachment.clone());
                view.input
                    .update(cx, |input, cx| input.set_text(text.clone(), cx));
                view.send(cx);
                assert!(view.busy);
                assert!(view.summary.has_messages);
                assert!(view.input.read(cx).content.is_empty());
                assert!(view.attachments.is_empty());
                let rows = view.transcript.read(cx).source_rows();
                assert_eq!(
                    rows.iter()
                        .filter(|row| row.first && row.is_prompt())
                        .count(),
                    1
                );
                assert_eq!(
                    rows.iter()
                        .filter(|row| row.is_prompt())
                        .map(|row| row.text.as_str())
                        .collect::<String>(),
                    text
                );
                assert_eq!(rows.last().unwrap().role, "assistant");
                let manifest = rows
                    .iter()
                    .find(|row| row.role == attachments::ROLE)
                    .unwrap();
                assert_eq!(
                    attachments::paths(manifest).unwrap(),
                    std::slice::from_ref(&attachment)
                );
                assert!(
                    locked(&view.store)
                        .unwrap()
                        .load(view.summary.id)
                        .unwrap()
                        .rows
                        .is_empty(),
                    "the bubble must exist before the background save runs"
                );
                rows[0].sent_at
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert!(!view.busy);
                let rows = view.transcript.read(cx).source_rows();
                assert_eq!(
                    rows.iter()
                        .filter(|row| row.first && row.is_prompt())
                        .count(),
                    1
                );
                assert_eq!(
                    rows[0].sent_at, sent_at,
                    "acceptance keeps the original send time"
                );
                assert_eq!(rows.last().unwrap().role, "error");
                assert_eq!(
                    rows,
                    locked(&view.store)
                        .unwrap()
                        .load(view.summary.id)
                        .unwrap()
                        .rows
                );
                // A later send must append after the failed message, not replace it.
                view.input
                    .update(cx, |input, cx| input.set_text("Try again".into(), cx));
                view.send(cx);
                assert_eq!(
                    view.transcript
                        .read(cx)
                        .source_rows()
                        .iter()
                        .filter(|row| row.first && row.is_prompt())
                        .count(),
                    2
                );
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                let rows = view.transcript.read(cx).source_rows();
                assert_eq!(
                    rows.iter()
                        .filter(|row| row.first && row.is_prompt())
                        .count(),
                    2
                );
                assert_eq!(
                    rows,
                    locked(&view.store)
                        .unwrap()
                        .load(view.summary.id)
                        .unwrap()
                        .rows
                );
            })
            .unwrap();
    }
}

#[gpui::test]
fn worktree_setup_shows_the_prompt_immediately_and_preserves_it_on_failure(
    cx: &mut TestAppContext,
) {
    let window = conversation(cx);
    window
        .update(cx, |view, _, cx| {
            view.settings.new_worktree = true;
            view.settings.plan = true;
            view.input.update(cx, |input, cx| {
                input.set_text("Start in a worktree".into(), cx)
            });
            view.send(cx);
            assert!(view.busy && view.preparing_worktree);
            assert_eq!(view.status, "Creating worktree…");
            assert!(view.input.read(cx).content.is_empty());
            assert!(!view.settings.plan);
            assert_eq!(
                view.transcript.read(cx).source_rows()[0].text,
                "Start in a worktree"
            );
            view.input
                .update(cx, |input, cx| input.set_text("Follow up".into(), cx));
            view.send(cx);
            assert_eq!(view.follow_ups.state.messages[0].text, "Follow up");
            assert_eq!(view.follow_ups.state.messages[0].mode, None);
            view.input
                .update(cx, |input, cx| input.set_text("Unsent draft".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            assert!(!view.busy && !view.preparing_worktree);
            assert_eq!(view.input.read(cx).content, "Unsent draft");
            assert!(view.follow_ups.state.paused);
            assert_eq!(view.follow_ups.state.messages[0].text, "Follow up");
            let rows = view.transcript.read(cx).source_rows();
            assert_eq!(rows[0].text, "Start in a worktree");
            assert_eq!(rows.last().unwrap().role, "error");
            assert_eq!(
                rows,
                locked(&view.store)
                    .unwrap()
                    .load(view.summary.id)
                    .unwrap()
                    .rows
            );
        })
        .unwrap();
}

#[gpui::test]
fn stopping_before_the_worker_runs_keeps_the_optimistic_message(cx: &mut TestAppContext) {
    for new_worktree in [false, true] {
        let window = conversation(cx);
        window
            .update(cx, |view, _, cx| {
                view.settings.new_worktree = new_worktree;
                view.input.update(cx, |input, cx| {
                    input.set_text("Keep this message".into(), cx)
                });
                view.send(cx);
                view.stop(cx);
                assert!(!view.busy);
                assert_eq!(
                    view.transcript.read(cx).source_rows()[0].text,
                    "Keep this message"
                );
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, cx| {
                assert!(!view.stopping);
                assert!(!view.preparing_worktree);
                let rows = view.transcript.read(cx).source_rows();
                assert_eq!(
                    rows.iter()
                        .filter(|row| row.first && row.is_prompt())
                        .count(),
                    1
                );
                assert_eq!(rows[0].text, "Keep this message");
                assert_eq!(
                    rows,
                    locked(&view.store)
                        .unwrap()
                        .load(view.summary.id)
                        .unwrap()
                        .rows
                );
                let turns = locked(&view.store)
                    .unwrap()
                    .agent_settings(view.summary.id)
                    .unwrap()
                    .unwrap_or_default()
                    .turns;
                // Native stops leave no row; the closed receipt keeps the stop
                // for completion reports after a reload.
                assert_eq!(
                    native_code_core::response::turn_end(rows, &turns),
                    native_code_core::response::TurnEnd::Stopped
                );
            })
            .unwrap();
    }
}

#[gpui::test]
fn budget_send_gate_reads_memory_while_the_store_lock_is_held(cx: &mut TestAppContext) {
    use native_code_core::usage_ledger::{
        BudgetPeriod, BudgetRule, BudgetTarget, Tokens, UsageRecord, local_day,
    };
    let dir = std::env::temp_dir().join(format!(
        "nc-budget-lock-{}-{}",
        std::process::id(),
        native_code_core::time::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("native-code.db");
    let store = Store::open_desktop(&path).unwrap();
    let mut summary = store.create("codex", "/missing/held-lock").unwrap();
    summary.provider = "fixture".into();
    let store = Arc::new(Mutex::new(store));
    // Prewarm the read connection while the writer is still free.
    let _ = crate::runtime::read_store(&store);
    let window = cx.update(|cx| {
        input::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                let mut view = Conversation::new(summary, store, cx);
                view.loaded = true;
                view
            })
        })
        .unwrap()
    });
    window
        .update(cx, |view, _, cx| {
            {
                let db = locked(&view.store).unwrap();
                let day = local_day(native_code_core::time::now_ms().min(i64::MAX as u64) as i64);
                db.set_usage_budget(
                    &BudgetTarget::Global,
                    Some(BudgetRule::new(BudgetPeriod::Daily, 1., 80.)),
                )
                .unwrap();
                db.record_usage(&UsageRecord {
                    session_id: 1,
                    turn_key: "seed-lock".into(),
                    at_ms: 0,
                    day,
                    project: "/repo".into(),
                    agent: "Main".into(),
                    agent_id: String::new(),
                    model: "claude-sonnet-5".into(),
                    harness: "claude".into(),
                    tokens: Tokens::default(),
                    user_messages: 1,
                    assistant_messages: 1,
                    has_token_data: true,
                    cost_usd: Some(2.0),
                })
                .unwrap();
                let overview = db
                    .usage_budget_overview(&[], native_code_core::time::now_ms() as i64)
                    .unwrap();
                crate::runtime::publish_budget_overview(&view.store, &overview);
            }
            let store = view.store.clone();
            let (locked_sender, locked_receiver) = std::sync::mpsc::channel();
            let (release_sender, release_receiver) = std::sync::mpsc::channel();
            let holder = std::thread::spawn(move || {
                let _guard = store.lock().unwrap();
                let _ = locked_sender.send(());
                let _ = release_receiver.recv_timeout(std::time::Duration::from_secs(5));
            });
            locked_receiver.recv().unwrap();
            view.input
                .update(cx, |input, cx| input.set_text("Held lock".into(), cx));
            let started = std::time::Instant::now();
            assert!(view.budget_block_for_send().is_some());
            view.send(cx);
            let elapsed = started.elapsed();
            assert!(
                elapsed < std::time::Duration::from_millis(16),
                "send gate waited on the held store lock: {elapsed:?}"
            );
            assert!(!view.busy);
            assert!(view.status.starts_with("Budget exceeded"));
            let _ = release_sender.send(());
            holder.join().unwrap();
        })
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn budget_pause_refuses_send_keeps_draft_and_reports_clear_error(cx: &mut TestAppContext) {
    use native_code_core::usage_ledger::{
        BudgetPeriod, BudgetRule, BudgetTarget, Tokens, UsageRecord, local_day,
    };
    let window = conversation(cx);
    window
        .update(cx, |view, _, cx| {
            {
                let db = locked(&view.store).unwrap();
                let day = local_day(native_code_core::time::now_ms().min(i64::MAX as u64) as i64);
                db.set_usage_budget(
                    &BudgetTarget::Global,
                    Some(BudgetRule::new(BudgetPeriod::Daily, 1., 80.)),
                )
                .unwrap();
                db.record_usage(&UsageRecord {
                    session_id: 1,
                    turn_key: "seed".into(),
                    at_ms: 0,
                    day,
                    project: "/repo".into(),
                    agent: "Main".into(),
                    agent_id: String::new(),
                    model: "claude-sonnet-5".into(),
                    harness: "claude".into(),
                    tokens: Tokens::default(),
                    user_messages: 1,
                    assistant_messages: 1,
                    has_token_data: true,
                    cost_usd: Some(2.0),
                })
                .unwrap();
                let overview = db
                    .usage_budget_overview(&[], native_code_core::time::now_ms() as i64)
                    .unwrap();
                crate::runtime::publish_budget_overview(&view.store, &overview);
            }
            view.input
                .update(cx, |input, cx| input.set_text("Keep my draft".into(), cx));
            view.send(cx);
            assert!(!view.busy, "paused budgets must not start a turn");
            assert_eq!(
                view.input.read(cx).content,
                "Keep my draft",
                "the composer keeps the user's typed message"
            );
            assert!(
                view.status.starts_with("Budget exceeded"),
                "status should carry the actionable error, got {}",
                view.status
            );
            assert!(
                view.transcript.read(cx).source_rows().is_empty(),
                "no optimistic user row is written for a blocked send"
            );
        })
        .unwrap();
}

#[gpui::test]
fn quick_submit_with_adopted_attachments_launches_immediately(cx: &mut TestAppContext) {
    let window = conversation(cx);
    let dir = std::env::temp_dir().join(format!(
        "native-code-submission-quick-{}-{}",
        std::process::id(),
        native_code_core::time::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let attachment = dir.join("shot.bmp");
    std::fs::write(&attachment, b"BM").unwrap();
    window
        .update(cx, |view, _, cx| {
            let settings = view.settings.clone();
            view.quick_attach(vec![attachment.clone()], cx);
            view.quick_submit("Inspect this".into(), settings, cx);
            assert!(
                view.busy,
                "the quick composer submits its attached turn immediately"
            );
            assert!(view.attachments.is_empty());
            assert!(view.input.read(cx).content.is_empty());
            let rows = view.transcript.read(cx).source_rows();
            let manifest = rows
                .iter()
                .find(|row| row.role == attachments::ROLE)
                .unwrap();
            assert_eq!(attachments::paths(manifest).unwrap(), vec![attachment]);
        })
        .unwrap();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn ask_screen_submit_sends_the_crop_and_refuses_to_overwrite_a_draft(cx: &mut TestAppContext) {
    let window = conversation(cx);
    let dir = std::env::temp_dir().join(format!(
        "native-code-submission-ask-screen-{}-{}",
        std::process::id(),
        native_code_core::time::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let crop = dir.join("selection.png");
    std::fs::write(&crop, [137, 80, 78, 71, 13, 10, 26, 10]).unwrap();
    window
        .update(cx, |view, _, cx| {
            view.ask_screen_submit("What is in this region?".into(), crop.clone(), cx)
                .unwrap();
            assert!(view.busy, "Ask the screen submits its crop immediately");
            assert!(view.attachments.is_empty());
            assert!(view.input.read(cx).content.is_empty());
            let rows = view.transcript.read(cx).source_rows();
            let manifest = rows
                .iter()
                .find(|row| row.role == attachments::ROLE)
                .unwrap();
            assert_eq!(attachments::paths(manifest).unwrap(), vec![crop.clone()]);
        })
        .unwrap();
    cx.run_until_parked();

    let draft_window = conversation(cx);
    let draft_crop = dir.join("draft-selection.png");
    std::fs::write(&draft_crop, [137, 80, 78, 71]).unwrap();
    draft_window
        .update(cx, |view, _, cx| {
            view.input.update(cx, |input, cx| {
                input.set_text("keep this draft".into(), cx);
            });
            let error = view
                .ask_screen_submit("replace?".into(), draft_crop.clone(), cx)
                .unwrap_err();
            assert!(error.contains("unsent draft"));
            assert!(!view.busy);
            assert!(view.attachments.is_empty());
            assert_eq!(view.input.read(cx).content.as_ref(), "keep this draft");
        })
        .unwrap();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn bot_turns_keep_their_own_images_and_leave_composer_attachments_alone(cx: &mut TestAppContext) {
    let window = conversation(cx);
    let dir = std::env::temp_dir().join(format!(
        "native-code-submission-bot-{}-{}",
        std::process::id(),
        native_code_core::time::now_ms()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let draft = dir.join("draft.png");
    let bot_image = dir.join("bot.png");
    std::fs::write(&draft, [137, 80, 78, 71]).unwrap();
    std::fs::write(&bot_image, [137, 80, 78, 71]).unwrap();
    window
        .update(cx, |view, _, cx| {
            view.summary.provider = "codex".into();
            view.configure_bot(
                native_code_core::bot::Bot::default(),
                dir.clone(),
                Default::default(),
                cx,
            );
            view.attachments.push(draft.clone());
            let message = native_code_core::bot::Message {
                id: "bot-turn".into(),
                text: "What is this?".into(),
                sent_at: Some(1),
                internal: false,
                unattended: false,
                error: None,
                attachments: vec![bot_image.to_string_lossy().into_owned()],
                delegation: None,
                room: None,
                thread: None,
                mode: native_code_core::delivery::SendMode::Steer,
                delivery: native_code_core::delivery::DeliveryStatus::Queued,
                telegram: None,
            };
            assert!(
                view.bot_dispatch(&message, cx),
                "an idle Bot accepts its queued message"
            );
            assert!(view.busy);
            assert_eq!(
                view.attachments,
                vec![draft.clone()],
                "the user's unsent composer attachment stays in the composer"
            );
            assert!(
                view.settings.attachments.is_empty(),
                "the transport snapshot is cleared once the worker owns it"
            );
        })
        .unwrap();
    cx.run_until_parked();
    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn removed_thread_notes_never_paint_in_threads_or_bots_and_legacy_data_stays(
    cx: &mut TestAppContext,
) {
    let store = Store::open(Path::new(":memory:")).unwrap();
    let summary = store.create("codex", "/tmp/no-thread-notes").unwrap();
    let session_id = summary.id;
    let legacy = r#"[{"id":"old","text":"Legacy note","createdAt":1,"updatedAt":1}]"#;
    let key = format!("thread-notes:{}", summary.id);
    store.save_setting(&key, legacy).unwrap();
    let shared = Arc::new(Mutex::new(store));
    let window = cx.update(|cx| {
        input::bind(cx);
        cx.set_reduce_motion(true);
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                let mut view = Conversation::new(summary, shared.clone(), cx);
                view.loaded = true;
                view.summary.has_messages = true;
                view
            })
        })
        .unwrap()
    });
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    visual.refresh().unwrap();
    cx.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("composer-box").is_some());
    assert!(visual.debug_bounds("thread-notes-panel").is_none());
    assert!(visual.debug_bounds("thread-notes-toggle").is_none());
    window
        .update(visual, |view, _, cx| {
            view.configure_bot(
                native_code_core::bot::Bot::default(),
                "/tmp".into(),
                Default::default(),
                cx,
            );
            cx.notify();
        })
        .unwrap();
    visual.refresh().unwrap();
    cx.run_until_parked();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("bot-composer").is_some());
    assert!(visual.debug_bounds("thread-notes-panel").is_none());
    assert!(visual.debug_bounds("thread-notes-toggle").is_none());
    window
        .read_with(visual, |view, cx| {
            assert!(view.thread_notes_absent(cx));
            assert_eq!(
                view.store.lock().unwrap().setting(&key).unwrap().as_deref(),
                Some(legacy),
                "legacy notes stay untouched in SQLite"
            );
            view.store.lock().unwrap().delete(session_id).unwrap();
            assert_eq!(
                view.store.lock().unwrap().setting(&key).unwrap().as_deref(),
                Some(legacy),
                "deleting the thread keeps legacy notes inert in SQLite"
            );
        })
        .unwrap();
}
