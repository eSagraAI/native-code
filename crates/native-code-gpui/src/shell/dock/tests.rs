use super::{
    chat::{LIMIT, Pending, Side, read_messages, settle},
    menu::{Choice, Kind},
    shape::{DOCK_LEFT, MARGIN, PANEL_HEIGHT, PANEL_WIDTH, SEAT, SEAT_PITCH, SIDE, dock_height},
    view::{CARD_LIFE, HIDE_AFTER},
    *,
};
use gpui::{Modifiers, TestAppContext, VisualTestContext, WindowHandle, point, size};
use native_code_core::transcript::Row;
use std::time::Duration;

const FRAME: Duration = Duration::from_millis(16);

struct Dock {
    shell: WindowHandle<Shell>,
    view: WindowHandle<DockView>,
    /// A thread with one answer in it, out of sight in the main window.
    thread: i64,
    /// An empty one, the main window's active tab.
    other: i64,
    bots: Vec<String>,
}

fn row(role: &str, text: &str) -> Row {
    Row {
        role: role.into(),
        text: text.into(),
        first: true,
        sent_at: None,
    }
}

/// A dock over a workspace with two idle threads and two Bots. Motion is
/// reduced, so everything is where it belongs at once.
fn dock(cx: &mut TestAppContext) -> Dock {
    let (shell, thread, other) = crate::shell::tests::window(cx);
    cx.update(|cx| cx.set_reduce_motion(true));
    let bots = shell
        .update(cx, |shell, _, cx| {
            shell.ensure_session(other, cx);
            let manager = shell.bot_manager();
            manager.update(cx, |bots, _| {
                ["Atlas", "Marea"]
                    .map(|name| {
                        let id = bots.roster.create(Vec::new()).id.clone();
                        bots.roster.get_mut(&id).unwrap().name = name.into();
                        id
                    })
                    .to_vec()
            })
        })
        .unwrap();
    let owner = shell
        .update(cx, |_, _, cx| cx.entity().downgrade())
        .unwrap();
    let view = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(window::WIDTH), px(window::HEIGHT)),
            ))),
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            cx.new(|cx| DockView::new(owner, window, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    Dock {
        shell,
        view,
        thread,
        other,
        bots,
    }
}

impl Dock {
    fn busy(&self, id: i64, busy: bool, cx: &mut TestAppContext) {
        self.shell
            .update(cx, |shell, _, cx| {
                shell.sessions[&id].update(cx, |view, cx| {
                    view.busy = busy;
                    cx.emit(crate::conversation::SessionChanged);
                    cx.notify();
                });
            })
            .unwrap();
        self.settle(cx);
    }

    /// Gives a Bot a loaded chat, on the session behind `thread`.
    fn chat_for(&self, bot: &str, thread: i64, cx: &mut TestAppContext) -> Entity<Conversation> {
        self.shell
            .update(cx, |shell, _, cx| {
                shell.bot_manager().update(cx, |bots, cx| {
                    bots.roster.get_mut(bot).unwrap().session_id = Some(thread);
                    bots.roster.hidden_sessions.push(thread);
                    bots.pane_chat(bot, cx)
                });
                cx.notify();
            })
            .unwrap();
        self.settle(cx);
        self.shell
            .update(cx, |shell, _, cx| {
                shell.bot_manager().read(cx).open_chat(bot).unwrap()
            })
            .unwrap()
    }

    fn settle(&self, cx: &mut TestAppContext) {
        self.shell.update(cx, |_, _, cx| cx.notify()).unwrap();
        cx.run_until_parked();
        self.view
            .update(cx, |_, window, cx| {
                cx.notify();
                window.refresh();
            })
            .unwrap();
        cx.run_until_parked();
    }

    fn read<T>(&self, cx: &mut TestAppContext, read: impl FnOnce(&DockView) -> T) -> T {
        self.view.update(cx, |view, _, _| read(view)).unwrap()
    }

    fn seats(&self, cx: &mut TestAppContext) -> Vec<(String, Mood)> {
        self.read(cx, |view| {
            view.slots
                .iter()
                .map(|slot| (slot.seat.name.clone(), slot.seat.mood))
                .collect()
        })
    }

    fn bounds(&self, selector: &str, cx: &mut TestAppContext) -> Option<Bounds<Pixels>> {
        let mut visual = VisualTestContext::from_window(self.view.into(), cx);
        visual.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
    }

    fn click(&self, selector: &str, cx: &mut TestAppContext) {
        let at = self
            .bounds(selector, cx)
            .unwrap_or_else(|| panic!("{selector} should be on screen"))
            .center();
        let mut visual = VisualTestContext::from_window(self.view.into(), cx);
        visual.simulate_click(at, Modifiers::default());
        self.settle(cx);
    }

    fn right_click(&self, selector: &str, cx: &mut TestAppContext) {
        let at = self.bounds(selector, cx).unwrap().center();
        let mut visual = VisualTestContext::from_window(self.view.into(), cx);
        visual.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        visual.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        self.settle(cx);
    }

    fn keys(&self, keys: &str, cx: &mut TestAppContext) {
        cx.simulate_keystrokes(self.view.into(), keys);
        self.settle(cx);
    }

    fn seat(&self, bot: usize) -> String {
        format!("dock-seat-bot-{}", self.bots[bot])
    }

    /// Plays `seconds` of motion, and says whether anything still moves.
    fn play(&self, seconds: f32, cx: &mut TestAppContext) -> bool {
        self.view
            .update(cx, |view, _, cx| {
                let mut moving = true;
                for _ in 0..(seconds / FRAME.as_secs_f32()) as usize {
                    moving = view.advance(FRAME, cx);
                }
                moving
            })
            .unwrap()
    }
}

#[gpui::test]
fn bots_keep_their_seats_and_threads_visit_while_they_work(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let names = |seats: Vec<(String, Mood)>| seats.into_iter().map(|s| s.0).collect::<Vec<_>>();
    assert_eq!(names(dock.seats(cx)), ["Atlas", "Marea"]);

    let seat = dock.bounds(&dock.seat(0), cx).unwrap();
    let next = dock.bounds(&dock.seat(1), cx).unwrap();
    let add = dock.bounds("dock-add", cx).unwrap();
    assert_eq!(seat.size, size(px(SEAT), px(SEAT)));
    assert_eq!(next.origin.y - seat.origin.y, px(SEAT_PITCH));
    assert_eq!(add.origin.y - next.origin.y, px(SEAT_PITCH));
    let body = dock.bounds("dock-body", cx).unwrap();
    assert_eq!(body.size.height, px(dock_height(2)));
    assert_eq!(body.center().y, px(MARGIN + PANEL_HEIGHT / 2.));

    dock.busy(dock.thread, true, cx);
    let seats = dock.seats(cx);
    assert_eq!(seats.len(), 3);
    assert_eq!(seats[2].1, Mood::Working);
    assert!(
        dock.bounds(&format!("dock-working-thread-{}", dock.thread), cx)
            .is_some()
    );
    // Finished but unread, it stays; once read, it leaves.
    dock.busy(dock.thread, false, cx);
    assert_eq!(dock.seats(cx)[2].1, Mood::Done);
    dock.shell
        .update(cx, |shell, _, cx| {
            shell.dock_seen(&SeatId::Thread(dock.thread), cx);
        })
        .unwrap();
    dock.settle(cx);
    assert_eq!(dock.seats(cx).len(), 2);
}

#[gpui::test]
fn a_bots_chat_is_not_a_thread_and_keeps_its_own_unread(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let chat = dock.chat_for(&dock.bots[0], dock.thread, cx);
    assert_eq!(dock.seats(cx)[0], ("Atlas".into(), Mood::Unread(1)));
    assert!(
        dock.bounds(&format!("dock-unread-bot-{}", dock.bots[0]), cx)
            .is_some()
    );
    chat.update(cx, |view, cx| {
        view.busy = true;
        cx.notify();
    });
    dock.settle(cx);
    let seats = dock.seats(cx);
    assert_eq!(seats.len(), 2, "a Bot's own chat is not a thread");
    assert_eq!(seats[0].1, Mood::Working, "work comes before unread");
}

#[gpui::test]
fn a_seat_opens_and_closes_its_chat(cx: &mut TestAppContext) {
    let dock = dock(cx);
    dock.chat_for(&dock.bots[0], dock.thread, cx);
    dock.click(&dock.seat(0), cx);
    let panel = dock.bounds("dock-chat", cx).expect("the chat is open");
    assert_eq!(panel.size, size(px(PANEL_WIDTH), px(PANEL_HEIGHT)));
    assert_eq!(panel.origin, point(px(MARGIN), px(MARGIN)));
    assert!(dock.bounds("dock-message-0", cx).is_some());
    assert_eq!(dock.seats(cx)[0].1, Mood::Idle, "opening it reads it");
    let typing = dock
        .view
        .update(cx, |view, window, cx| {
            view.composer.read(cx).focus_handle(cx).is_focused(window)
        })
        .unwrap();
    assert!(typing, "the composer takes the keyboard");

    // Another seat takes the panel over; its own seat closes it.
    dock.click(&dock.seat(1), cx);
    assert_eq!(
        dock.read(cx, |view| view.chat_seat().cloned()),
        Some(SeatId::Bot(dock.bots[1].clone()))
    );
    dock.click(&dock.seat(1), cx);
    assert!(dock.bounds("dock-chat", cx).is_none());

    dock.click(&dock.seat(0), cx);
    dock.keys("escape", cx);
    assert!(dock.bounds("dock-chat", cx).is_none());
    let focused = dock
        .view
        .update(cx, |view, window, _| view.slots[0].focus.is_focused(window))
        .unwrap();
    assert!(focused, "focus goes back to the seat");
}

#[gpui::test]
fn a_draft_waits_in_its_own_chat(cx: &mut TestAppContext) {
    let dock = dock(cx);
    dock.click(&dock.seat(0), cx);
    dock.view
        .update(cx, |view, _, cx| {
            view.composer
                .update(cx, |input, cx| input.set_text("Half a thought".into(), cx));
        })
        .unwrap();
    dock.click(&dock.seat(1), cx);
    let content = |cx: &mut TestAppContext| {
        dock.view
            .update(cx, |view, _, cx| view.composer.read(cx).content.to_string())
            .unwrap()
    };
    assert_eq!(content(cx), "");
    dock.click(&dock.seat(0), cx);
    assert_eq!(content(cx), "Half a thought");
}

#[gpui::test]
fn a_message_goes_to_the_bot_and_nothing_else_moves(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let chat = dock.chat_for(&dock.bots[0], dock.thread, cx);
    // A spent limit keeps the message queued, so no provider runs.
    chat.update(cx, |chat, _| {
        chat.settings.usage_limit = Some(Default::default());
    });
    dock.click(&dock.seat(0), cx);
    dock.view
        .update(cx, |view, _, cx| {
            view.composer
                .update(cx, |input, cx| input.set_text("Hello Bot".into(), cx));
        })
        .unwrap();
    dock.settle(cx);
    dock.click("dock-send", cx);
    dock.shell
        .update(cx, |shell, _, cx| {
            let bots = shell.bot_manager();
            let bots = bots.read(cx);
            assert!(
                bots.roster
                    .get(&dock.bots[0])
                    .unwrap()
                    .outbox
                    .iter()
                    .any(|message| message.text == "Hello Bot")
            );
            assert_eq!(bots.active, None, "the workspace stays where it was");
        })
        .unwrap();
    dock.view
        .update(cx, |view, _, cx| {
            assert_eq!(view.composer.read(cx).content.as_ref(), "");
            assert_eq!(view.pending[&dock.thread][0].text, "Hello Bot");
        })
        .unwrap();
}

#[gpui::test]
fn the_send_button_stops_a_running_turn(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let chat = dock.chat_for(&dock.bots[0], dock.thread, cx);
    chat.update(cx, |view, cx| {
        view.busy = true;
        cx.notify();
    });
    dock.settle(cx);
    dock.click(&dock.seat(0), cx);
    assert!(dock.bounds("dock-typing", cx).is_some());
    dock.click("dock-send", cx);
    assert!(!chat.read_with(cx, |chat, _| chat.responding()));
    assert!(dock.bounds("dock-typing", cx).is_none());
}

#[gpui::test]
fn a_waiting_thread_is_answered_from_the_dock(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let answers = dock
        .shell
        .update(cx, |shell, _, cx| {
            let answers = shell.sessions[&dock.other].update(cx, |view, cx| {
                view.busy = true;
                let approval = native_code_core::agent::Approval {
                    id: "dock-allow".into(),
                    title: "Run command".into(),
                    detail: "npm run check:fast".into(),
                    can_remember: true,
                };
                view.seed_provider_requests(vec![approval], Vec::new(), cx)
            });
            shell.refresh_needs_you(cx);
            answers
        })
        .unwrap();
    dock.settle(cx);
    let key = format!("thread-{}", dock.other);
    assert_eq!(dock.seats(cx)[2].1, Mood::Waiting);
    assert!(dock.bounds(&format!("dock-waiting-{key}"), cx).is_some());
    dock.click(&format!("dock-seat-{key}"), cx);
    assert!(dock.bounds("dock-request", cx).is_some());
    dock.click("dock-answer-allow", cx);
    let answer = answers.try_recv().expect("the agent hears the answer");
    assert_eq!(answer.id, "dock-allow");
    dock.shell
        .update(cx, |shell, _, cx| {
            assert!(!shell.sessions[&dock.other].read(cx).needs_approval());
        })
        .unwrap();
    assert!(dock.bounds("dock-request", cx).is_none());
}

#[gpui::test]
fn menus_open_beside_the_dock_and_follow_the_keyboard(cx: &mut TestAppContext) {
    let dock = dock(cx);
    dock.right_click(&dock.seat(0), cx);
    let menu = dock.bounds("dock-menu", cx).unwrap();
    assert!(menu.right() <= px(MARGIN + DOCK_LEFT));
    dock.keys("down down up", cx);
    assert_eq!(
        dock.read(cx, |view| view.menu.as_ref().unwrap().lit),
        Some(0)
    );
    dock.keys("escape", cx);
    assert!(dock.bounds("dock-menu", cx).is_none());

    // Take Marea out of the dock, then bring it back from the add menu.
    let choose = |kind: Kind, choice: Choice, cx: &mut TestAppContext| {
        dock.view
            .update(cx, |view, window, cx| {
                view.open_menu(kind, shape::p(430., 280.), window, cx);
                let entries = view.entries(cx);
                assert!(
                    DockView::items(&entries)
                        .iter()
                        .any(|item| item.choice == choice)
                );
                view.choose(choice, window, cx);
            })
            .unwrap();
        dock.settle(cx);
    };
    let marea = dock.bots[1].clone();
    choose(
        Kind::Seat(SeatId::Bot(marea.clone())),
        Choice::Remove(marea.clone()),
        cx,
    );
    assert_eq!(dock.seats(cx).len(), 1);
    dock.shell
        .update(cx, |shell, _, _| {
            assert_eq!(
                shell.workspace.preferences.dock_bots,
                Some(vec![dock.bots[0].clone()])
            );
        })
        .unwrap();
    choose(Kind::Add, Choice::Keep(marea), cx);
    assert_eq!(dock.seats(cx).len(), 2);
}

#[gpui::test]
fn a_bot_out_of_the_dock_visits_while_it_has_something_to_say(cx: &mut TestAppContext) {
    let dock = dock(cx);
    dock.shell
        .update(cx, |shell, _, cx| shell.dock_keep(Vec::new(), cx))
        .unwrap();
    dock.settle(cx);
    assert!(dock.seats(cx).is_empty());
    dock.chat_for(&dock.bots[0], dock.thread, cx);
    assert_eq!(dock.seats(cx), [("Atlas".into(), Mood::Unread(1))]);
    // It keeps its seat while its chat is open, though it has been read.
    dock.click(&dock.seat(0), cx);
    assert_eq!(dock.seats(cx), [("Atlas".into(), Mood::Idle)]);
    dock.keys("escape", cx);
    assert!(dock.seats(cx).is_empty());
}

#[gpui::test]
fn the_arrows_walk_the_dock_and_reorder_it(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let focused = |cx: &mut TestAppContext| {
        dock.view
            .update(cx, |view, window, _| {
                view.slots
                    .iter()
                    .find(|slot| slot.focus.is_focused(window))
                    .map(|slot| slot.seat.name.clone())
            })
            .unwrap()
    };
    dock.view
        .update(cx, |view, window, cx| {
            window.focus(&view.slots[0].focus.clone(), cx);
        })
        .unwrap();
    dock.keys("down", cx);
    assert_eq!(focused(cx).as_deref(), Some("Marea"));
    dock.keys("down", cx);
    assert_eq!(focused(cx), None, "the add button follows the last seat");
    dock.keys("down", cx);
    assert_eq!(focused(cx).as_deref(), Some("Atlas"));
    dock.keys("alt-down", cx);
    assert_eq!(dock.seats(cx)[1].0, "Atlas");
    assert_eq!(focused(cx).as_deref(), Some("Atlas"));
    dock.keys("enter", cx);
    // A focused button is pressed when the key comes back up.
    VisualTestContext::from_window(dock.view.into(), cx).simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    dock.settle(cx);
    assert!(dock.bounds("dock-chat", cx).is_some());
}

#[gpui::test]
fn tab_reaches_every_control(cx: &mut TestAppContext) {
    let dock = dock(cx);
    dock.click(&dock.seat(0), cx);
    let mut seen = Vec::new();
    let mut seats = 0;
    // The handle, two seats, the add button and the chat's own controls.
    for _ in 0..12 {
        dock.keys("tab", cx);
        dock.view
            .update(cx, |view, window, cx| {
                let focus = window.focused(cx).expect("Tab keeps the focus in the dock");
                seats += usize::from(view.slots.iter().any(|slot| slot.focus == focus));
                if !seen.contains(&focus) {
                    seen.push(focus);
                }
            })
            .unwrap();
    }
    assert!(seen.len() >= 9, "{} stops", seen.len());
    assert!(seats >= 2);
}

#[gpui::test]
fn dock_settings_open_on_the_docks_own_row(cx: &mut TestAppContext) {
    let dock = dock(cx);
    dock.shell
        .update(cx, |shell, window, cx| {
            crate::shell::bind_keys(cx);
            shell.window_handle = Some(window.window_handle());
            shell.dock_open_settings(cx);
        })
        .unwrap();
    dock.settle(cx);
    let mut visual = VisualTestContext::from_window(dock.shell.into(), cx);
    visual.refresh().unwrap();
    visual.run_until_parked();
    assert!(visual.debug_bounds("settings-toggle-top-dock").is_some());
}

#[gpui::test]
fn dragging_a_seat_reorders_the_dock_without_opening_it(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let from = dock.bounds(&dock.seat(0), cx).unwrap().center();
    let to = dock.bounds(&dock.seat(1), cx).unwrap().center();
    let drag = |cx: &mut TestAppContext| {
        let mut visual = VisualTestContext::from_window(dock.view.into(), cx);
        visual.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        visual.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
    };
    drag(cx);
    assert_eq!(dock.seats(cx)[0].0, "Marea");
    dock.keys("escape", cx);
    assert_eq!(dock.seats(cx)[0].0, "Atlas", "Escape puts it back");
    let mut visual = VisualTestContext::from_window(dock.view.into(), cx);
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());

    drag(cx);
    let mut visual = VisualTestContext::from_window(dock.view.into(), cx);
    visual.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    dock.settle(cx);
    assert_eq!(dock.seats(cx)[0].0, "Marea");
    assert!(dock.bounds("dock-chat", cx).is_none());
    dock.shell
        .update(cx, |shell, _, _| {
            assert_eq!(
                shell.workspace.preferences.dock_bots,
                Some(vec![dock.bots[1].clone(), dock.bots[0].clone()])
            );
        })
        .unwrap();
}

#[gpui::test]
fn an_idle_dock_tucks_away_and_a_touch_brings_it_back(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let hover = |hovered: bool, cx: &mut TestAppContext| {
        let x = if hovered {
            MARGIN + DOCK_LEFT + 4.
        } else {
            -20.
        };
        VisualTestContext::from_window(dock.view.into(), cx).simulate_mouse_move(
            point(px(x), px(MARGIN + PANEL_HEIGHT / 2.)),
            None,
            Modifiers::default(),
        );
        dock.settle(cx);
    };
    hover(false, cx);
    assert!(!dock.read(cx, |view| view.tucked));
    cx.executor().advance_clock(HIDE_AFTER + FRAME);
    dock.settle(cx);
    assert!(dock.read(cx, |view| view.tucked));
    assert!(dock.bounds("dock-strip", cx).is_some());
    assert!(dock.bounds("dock-body", cx).is_none());
    let parts = dock.read(cx, |view| view.parts(false)).unwrap();
    assert_eq!(parts.len(), 1, "only the strip takes the pointer");
    assert_eq!((parts[0].x + parts[0].w, parts[0].w), (SIDE, 6.));

    hover(true, cx);
    assert!(dock.bounds("dock-body", cx).is_some());
    // An open chat keeps it out after the pointer leaves.
    dock.click(&dock.seat(0), cx);
    hover(false, cx);
    cx.executor().advance_clock(HIDE_AFTER * 2);
    dock.settle(cx);
    assert!(!dock.read(cx, |view| view.tucked));

    dock.shell
        .update(cx, |shell, _, cx| {
            shell.workspace.preferences.top_dock_autohide = false;
            cx.notify();
        })
        .unwrap();
    dock.keys("escape", cx);
    cx.executor().advance_clock(HIDE_AFTER * 2);
    dock.settle(cx);
    assert!(!dock.read(cx, |view| view.tucked));
}

#[gpui::test]
fn finished_work_waits_on_the_shelf_until_it_is_seen(cx: &mut TestAppContext) {
    let dock = dock(cx);
    dock.busy(dock.thread, true, cx);
    dock.busy(dock.thread, false, cx);
    let card = format!("dock-card-thread-{}", dock.thread);
    let bounds = dock.bounds(&card, cx).expect("the result is on the shelf");
    assert_eq!(bounds.right(), px(MARGIN + DOCK_LEFT - 12.));
    assert_eq!(bounds.size.height, px(40.));

    let age = |hovered: bool, cx: &mut TestAppContext| {
        dock.view
            .update(cx, |view, _, cx| {
                view.hovered = hovered;
                view.age_shelf(CARD_LIFE, cx);
            })
            .unwrap();
        dock.settle(cx);
    };
    age(true, cx);
    assert!(dock.bounds(&card, cx).is_some(), "looking at it keeps it");
    age(false, cx);
    assert!(dock.bounds(&card, cx).is_none());

    // Opening it from the shelf reads it.
    dock.busy(dock.thread, true, cx);
    dock.busy(dock.thread, false, cx);
    dock.click(&card, cx);
    assert_eq!(
        dock.read(cx, |view| view.chat_seat().cloned()),
        Some(SeatId::Thread(dock.thread))
    );
    assert!(dock.read(cx, |view| view.cards.is_empty()));
}

#[gpui::test]
fn the_panel_grows_out_of_the_dock_and_everything_comes_to_rest(cx: &mut TestAppContext) {
    let dock = dock(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    let open = |cx: &mut TestAppContext| {
        dock.view
            .update(cx, |view, window, cx| {
                view.toggle_chat(SeatId::Bot(dock.bots[0].clone()), window, cx);
            })
            .unwrap();
    };
    open(cx);
    dock.play(0.12, cx);
    let halfway = dock.read(cx, |view| view.values());
    assert!(halfway.open > 0.05 && halfway.open < 0.98, "{halfway:?}");
    assert!(!shape::liquid(&halfway).is_empty());
    assert!(!dock.play(4., cx), "the open panel rests");
    assert_eq!(dock.read(cx, |view| view.values().open), 1.);
    open(cx);
    assert!(
        dock.read(cx, |view| view.chat.is_some()),
        "the chat stays drawn while its panel closes"
    );
    assert!(!dock.play(4., cx), "the closed panel rests");
    assert!(dock.read(cx, |view| view.chat.is_none()));
    let resting = dock.read(cx, |view| view.values());
    assert!(shape::liquid(&resting).is_empty(), "{resting:?}");
}

#[gpui::test]
fn a_new_seat_arrives_as_a_drop_and_a_removed_one_leaves(cx: &mut TestAppContext) {
    let dock = dock(cx);
    cx.update(|cx| cx.set_reduce_motion(false));
    dock.shell
        .update(cx, |shell, _, cx| {
            shell.dock_keep(vec![dock.bots[0].clone()], cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert!(dock.read(cx, |view| view.slots.iter().any(|slot| slot.leaving)));
    assert!(!dock.play(4., cx));
    assert_eq!(dock.seats(cx).len(), 1);

    dock.shell
        .update(cx, |shell, _, cx| shell.dock_keep(dock.bots.clone(), cx))
        .unwrap();
    cx.run_until_parked();
    dock.play(0.15, cx);
    dock.read(cx, |view| {
        assert!(view.values().drop_radius > 0.);
        assert_eq!(view.slots[1].scale.value, 0., "it waits for its drop");
    });
    assert!(!dock.play(4., cx));
    dock.read(cx, |view| {
        assert_eq!(view.values().drop_radius, 0.);
        assert_eq!(view.slots[1].scale.value, 1.);
    });
}

#[gpui::test]
fn only_what_is_drawn_takes_the_pointer(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let reaches = |x: f32, y: f32, cx: &mut TestAppContext| {
        dock.read(cx, |view| view.parts(false))
            .unwrap()
            .iter()
            .any(|part| {
                (part.x..part.x + part.w).contains(&x) && (part.y..part.y + part.h).contains(&y)
            })
    };
    let middle = PANEL_HEIGHT / 2.;
    assert!(reaches(DOCK_LEFT + 10., middle, cx));
    assert!(!reaches(100., middle, cx), "the app behind takes it");
    dock.click(&dock.seat(0), cx);
    assert!(reaches(100., middle, cx));
    assert!(
        dock.read(cx, |view| view.parts(true)).is_none(),
        "a moving dock takes the whole window"
    );
}

#[gpui::test]
fn losing_the_keyboard_closes_the_chat_unless_it_is_pinned(cx: &mut TestAppContext) {
    let dock = dock(cx);
    let leave = |cx: &mut TestAppContext| {
        let mut visual = VisualTestContext::from_window(dock.view.into(), cx);
        visual.update(|window, _| window.activate_window());
        visual.run_until_parked();
        visual.deactivate_window();
        dock.settle(cx);
    };
    dock.click(&dock.seat(0), cx);
    dock.click("dock-chat-pin", cx);
    leave(cx);
    assert!(dock.bounds("dock-chat", cx).is_some());
    dock.click("dock-chat-pin", cx);
    leave(cx);
    assert!(dock.bounds("dock-chat", cx).is_none());
}

#[test]
fn a_bot_says_the_most_urgent_thing_first() {
    let seat = |state: &'static str, unread: usize| {
        Seat::bot(
            DockBot {
                id: "a".into(),
                label: "Atlas".into(),
                mascot: "ghost".into(),
                color: 0x3366cc,
                state,
                unread,
            },
            true,
        )
    };
    let mood = |state, unread| seat(state, unread).mood;
    assert_eq!(mood("waiting", 2), Mood::Waiting);
    assert_eq!(mood("blocked", 0), Mood::Waiting);
    assert_eq!(mood("working", 2), Mood::Working);
    assert_eq!(mood("done", 2), Mood::Unread(2));
    assert_eq!(mood("done", 0), Mood::Idle);
    assert!(bot_busy("waiting") && !bot_busy("done"));
    // The badge says it works; the face stays calm.
    assert!(seat("working", 0).face == seat("idle", 0).face);
}

#[test]
fn the_chat_reads_the_last_messages_and_leaves_the_work_out() {
    let mut rows = vec![
        row("user", "Hello"),
        row("tool", "{}"),
        row("assistant", "First "),
        row("error", "Stopped"),
        row("error", "No network"),
    ];
    let mut tail = row("assistant", "half");
    tail.first = false;
    rows.insert(3, tail);
    let (messages, shortened) = read_messages(&rows, &[]);
    let read: Vec<_> = messages
        .iter()
        .map(|message| (message.at, message.side, message.text.as_ref()))
        .collect();
    assert_eq!(
        read,
        [
            (0, Side::Mine, "Hello"),
            (2, Side::Theirs, "First half"),
            (5, Side::Error, "No network"),
        ]
    );
    assert!(!shortened);
    let long: Vec<_> = (0..LIMIT + 5).map(|_| row("user", "Hi")).collect();
    let (messages, shortened) = read_messages(&long, &[]);
    assert_eq!((messages.len(), shortened), (LIMIT, true));
    assert_eq!(messages[0].at, 5);
}

#[test]
fn a_sent_message_waits_until_the_transcript_has_it() {
    let mut pending = vec![Pending {
        text: "Hi".into(),
        after: 1,
    }];
    settle(&mut pending, &[row("user", "Hi")]);
    assert_eq!(pending.len(), 1, "an older one does not count");
    settle(
        &mut pending,
        &[
            row("user", "Hi"),
            row("assistant", "Yes"),
            row("user", "Hi"),
        ],
    );
    assert!(pending.is_empty());
}
