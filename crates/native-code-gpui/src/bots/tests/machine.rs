use super::*;
use crate::{
    machines::{Machines, host_for_test, old_host_for_test},
    runtime::remote::live::Live,
};
use native_code_core::remote::Machine;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// The live machine transport is installed as the process-wide default
/// connection, so tests that move a Bot to a live machine take turns.
static MACHINE_TEST_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// Lets the app, its workers and the machine get on until something shows.
fn until(
    s: &Setup,
    cx: &mut TestAppContext,
    what: &str,
    ready: impl Fn(&Bots, &gpui::App) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        s.manager.update(cx, |m, cx| {
            for chat in m.chats.values().cloned().collect::<Vec<_>>() {
                chat.update(cx, |chat, cx| chat.sync_remote_for_test(cx));
            }
        });
        if s.manager.read_with(cx, |m, cx| ready(m, cx)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "waiting for {what}: {:?}",
            s.manager.read_with(cx, |m, cx| (
                m.error.clone(),
                m.roster.get(&s.id).map(|bot| bot.outbox.clone()),
                m.chats
                    .get(&s.id)
                    .map(|chat| chat.read(cx).bot_status().to_owned()),
            ))
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn say(s: &Setup, cx: &mut TestAppContext, text: &str) {
    s.manager.update(cx, |m, cx| {
        m.enqueue_user(
            &s.id,
            text.into(),
            Vec::new(),
            native_code_core::delivery::SendMode::Queue,
            cx,
        );
    });
}

fn shows(m: &Bots, cx: &gpui::App, id: &str, text: &str) -> usize {
    m.chats.get(id).map_or(0, |chat| {
        chat.read(cx)
            .bot_rows(cx)
            .iter()
            .filter(|row| row.text.contains(text))
            .count()
    })
}

/// The app's end of the bridge. A turn shares the interface's thread here, so
/// its calls are answered from another one.
fn serve_app(s: &Setup, cx: &mut TestAppContext) -> mpsc::Receiver<(i64, String)> {
    let (server, calls) = bot::bridge::Server::start().unwrap();
    s.manager.update(cx, |m, _| m.bridge = Some(server));
    let (seen, asked) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(call) = calls.recv_blocking() {
            let _ = seen.send((call.session, call.action));
            let _ = call.reply.send(Ok(json!({"todos":["Regar"]})));
        }
    });
    asked
}

struct Moved {
    s: Setup,
    machines: Entity<Machines>,
    asked: mpsc::Receiver<(i64, String)>,
    live: Live,
}

/// A Bot whose chat has just moved to a live machine.
fn moved(cx: &mut TestAppContext) -> Moved {
    cx.executor().allow_parking();
    let live = Live::new();
    let machines = cx.update(|cx| Machines::connect_for_test(live.client.clone(), cx));
    let s = setup(cx);
    native_code_core::remote::set_default_connections(live.client.clone());
    let asked = serve_app(&s, cx);
    let environment = live.machine.environment_id.clone();
    until(&s, cx, "the machine to answer", |_, cx| {
        machines
            .read(cx)
            .find(&environment)
            .is_some_and(|paired| paired.online())
    });
    s.manager.update(cx, |m, cx| {
        m.chats[&s.id].update(cx, |chat, cx| {
            chat.bot_post("assistant", "We agreed to water on Mondays".into(), cx)
                .unwrap();
        });
        m.move_bot(&s.id, Some(environment), cx);
    });
    until(&s, cx, "its chat there", |m, cx| {
        m.chats
            .get(&s.id)
            .is_some_and(|chat| chat.read(cx).summary.id < 0 && chat.read(cx).bot_history_ready())
    });
    Moved {
        s,
        machines,
        asked,
        live,
    }
}

fn host_session(s: &Setup, session: i64) -> String {
    locked(&s.store)
        .unwrap()
        .remote_session(session)
        .unwrap()
        .unwrap()
        .session_id
        .unwrap()
}

#[gpui::test]
fn a_heartbeat_runs_on_the_machine_and_reports_in_the_chat(cx: &mut TestAppContext) {
    let _guard = MACHINE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let Moved { s, live, .. } = moved(cx);
    s.manager.update(cx, |m, cx| {
        m.start_heartbeat(&s.id, "Check the garden".into(), cx)
    });
    until(&s, cx, "its report", |m, cx| {
        m.running.is_empty() && shows(m, cx, &s.id, "Done on the machine") == 1
    });
    assert!(live.agent.prompts.lock().unwrap()[0].contains("Check the garden"));
    s.manager.read_with(cx, |m, _| assert_eq!(m.error, None));
}

#[gpui::test]
fn a_bot_lives_on_a_machine_survives_a_lost_connection_and_comes_back(cx: &mut TestAppContext) {
    let _guard = MACHINE_TEST_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let Moved {
        s,
        machines,
        asked,
        live,
    } = moved(cx);
    let environment = live.machine.environment_id.clone();
    let workspace = s.manager.read_with(cx, |m, _| {
        let bot = m.roster.get(&s.id).unwrap();
        bot.machine.clone().unwrap().workspace.unwrap()
    });
    assert!(crate::bots::machine::is_remote(&workspace));

    // It works there, and reaches the app here.
    say(&s, cx, "Please use the app");
    until(&s, cx, "its answer", |m, cx| {
        shows(m, cx, &s.id, "Regar") == 1
    });
    let session = s
        .manager
        .read_with(cx, |m, cx| m.chats[&s.id].read(cx).summary.id);
    assert_eq!(asked.try_recv(), Ok((session, "todos.list".into())));
    let first = live.agent.prompts.lock().unwrap()[0].clone();
    assert!(first.contains("We agreed to water on Mondays"), "{first}");
    until(&s, cx, "the turn to settle", |m, cx| {
        !m.bot_busy(&s.id, cx) && m.roster.get(&s.id).unwrap().outbox.is_empty()
    });

    // Without the machine its messages wait; back again, they arrive once.
    live.unplug();
    until(&s, cx, "the machine to be missed", |m, cx| {
        machines
            .read(cx)
            .find(&environment)
            .is_some_and(|paired| paired.offline())
            && m.chats.contains_key(&s.id)
    });
    say(&s, cx, "Water the tomatoes");
    cx.run_until_parked();
    s.manager.read_with(cx, |m, _| {
        assert_eq!(m.roster.get(&s.id).unwrap().outbox.len(), 1);
    });
    live.plug_in();
    until(&s, cx, "the waiting message", |m, cx| {
        shows(m, cx, &s.id, "Done on the machine") == 1
            && m.roster.get(&s.id).unwrap().outbox.is_empty()
            && !m.bot_busy(&s.id, cx)
    });
    let arrived = live
        .blocks(&host_session(&s, session))
        .iter()
        .filter(|block| block["text"] == "Water the tomatoes")
        .count();
    assert_eq!(arrived, 1);

    // Home again: a chat on this computer, told what went on.
    s.manager.update(cx, |m, cx| m.move_bot(&s.id, None, cx));
    until(&s, cx, "its chat here", |m, cx| {
        m.chats
            .get(&s.id)
            .is_some_and(|chat| chat.read(cx).summary.id > 0)
    });
    s.manager.read_with(cx, |m, cx| {
        assert!(m.roster.get(&s.id).unwrap().machine.is_none());
        let chat = m.chats[&s.id].read(cx);
        let handoff = chat.settings.handoff.as_ref().unwrap();
        assert!(
            handoff.brief.contains("Water the tomatoes"),
            "{}",
            handoff.brief
        );
    });
}

#[gpui::test]
fn runs_on_shows_each_machine_and_says_why_one_cannot_be_used(cx: &mut TestAppContext) {
    let machine = |id: &str, name: &str| Machine {
        id: id.into(),
        name: name.into(),
        environment_id: id.into(),
        endpoint: "http://127.0.0.1:1".into(),
        ssh: None,
        paused: false,
        relay: None,
        relay_online: None,
        last_seen_at: None,
    };
    cx.update(|cx| {
        Machines::install_for_test(
            vec![
                (machine("mac", "Mac de casa"), Ok(host_for_test())),
                (machine("nas", "NAS"), Err("Connection refused".into())),
                (machine("old", "Old box"), Ok(old_host_for_test())),
            ],
            cx,
        )
    });
    let s = setup(cx);
    let visual = &mut gpui::VisualTestContext::from_window(s.window.into(), cx);
    let draw = |visual: &mut gpui::VisualTestContext| {
        for _ in 0..3 {
            visual.run_until_parked();
            visual.refresh().unwrap();
        }
    };
    s.manager.update(visual, |m, cx| {
        m.show_workplace();
        cx.notify();
    });
    draw(visual);
    for tile in ["bot-runs-here", "bot-runs-on-mac", "bot-runs-on-nas"] {
        assert!(visual.debug_bounds(tile).is_some(), "{tile}");
    }
    let here = visual.debug_bounds("bot-runs-here").unwrap();
    let mac = visual.debug_bounds("bot-runs-on-mac").unwrap();
    let nas = visual.debug_bounds("bot-runs-on-nas").unwrap();
    assert_eq!(here.top(), mac.top());
    assert_eq!(mac.top(), nas.top());
    assert!(mac.left() > here.left());
    assert!(nas.left() > mac.left());
    assert!(
        (here.size.width - mac.size.width).abs() <= px(1.),
        "here {} mac {} nas {}",
        here.size.width,
        mac.size.width,
        nas.size.width
    );
    assert!(
        (mac.size.width - nas.size.width).abs() <= px(1.),
        "here {} mac {} nas {}",
        here.size.width,
        mac.size.width,
        nas.size.width
    );
    assert!(visual.debug_bounds("bot-machine-problem").is_none());
    assert!(visual.debug_bounds("bot-workplace").is_some());

    // A machine that does not answer can still be chosen, and says so.
    s.manager.update(visual, |m, cx| {
        m.settings_scroll
            .scroll_to_top_of_item(super::super::panels::RUNS_ON_HEADING);
        cx.notify();
    });
    draw(visual);
    let tile = visual.debug_bounds("bot-runs-on-nas").unwrap().center();
    visual.simulate_click(tile, Default::default());
    draw(visual);
    s.manager.read_with(visual, |m, _| {
        let bot = m.roster.get(&s.id).unwrap();
        assert_eq!(bot.environment(), Some("nas"), "{:?} at {tile:?}", m.error);
        assert!(
            !bot.machine.as_ref().unwrap().allow_computer,
            "off until allowed"
        );
    });
    assert!(visual.debug_bounds("bot-machine-problem").is_some());
    assert!(
        visual.debug_bounds("bot-workplace").is_none(),
        "the container desktop is for Bots on this computer"
    );
    // Its screen here is a permission of its own, and nothing turns it on.
    let allowed = |visual: &mut gpui::VisualTestContext| {
        s.manager.read_with(visual, |m, _| {
            let bot = m.roster.get(&s.id).unwrap();
            bot.machine.as_ref().unwrap().allow_this_pc
        })
    };
    assert!(!allowed(visual));
    let toggle = visual.debug_bounds("bot-machine-this-pc").unwrap().center();
    visual.simulate_click(toggle, Default::default());
    draw(visual);
    assert!(allowed(visual));

    // An older host says what it lacks; one that never answered does not.
    assert!(visual.debug_bounds("bot-machine-dated").is_none());
    let tile = visual.debug_bounds("bot-runs-on-old").unwrap().center();
    visual.simulate_click(tile, Default::default());
    draw(visual);
    assert!(!allowed(visual), "another machine starts without it");
    assert!(visual.debug_bounds("bot-machine-dated").is_some());
    let tile = visual.debug_bounds("bot-runs-on-nas").unwrap().center();
    visual.simulate_click(tile, Default::default());
    draw(visual);

    s.manager.update(visual, |m, cx| {
        m.settings = None;
        cx.notify();
    });
    draw(visual);
    assert!(visual.debug_bounds("bot-topbar-machine").is_some());
    assert!(
        visual.debug_bounds("bot-chat-machine-problem").is_some(),
        "the chat says why it cannot open"
    );
}
