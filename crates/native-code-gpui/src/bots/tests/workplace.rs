//! "Where Ada works": the card in the Bot's settings and its quiet marks.
use super::*;
use crate::desktop_view::{self, Desktops, place_state};
use gpui::VisualTestContext;
use native_code_core::desktops::{
    BuildState, ContainerState, DesktopTarget, DesktopView, EngineState, Overview, QueueView,
    Workplace,
};

fn docker(state: EngineState, image: bool) -> Overview {
    let mut overview = Overview {
        checked: true,
        ..Default::default()
    };
    overview.engine.state = state;
    overview.image = image.then(Default::default);
    overview
}

fn desktop(name: String, bot: &str, state: ContainerState) -> DesktopView {
    DesktopView {
        name,
        shared: bot.is_empty(),
        bot: bot.into(),
        state,
        can_view: true,
        ..Default::default()
    }
}

/// The Bot's settings with room for the whole page.
fn open_settings(s: &Setup, overview: Overview, cx: &mut TestAppContext) -> VisualTestContext {
    cx.update(|cx| {
        cx.set_reduce_motion(true);
        Desktops::install_for_test(overview, cx);
    });
    s.manager.update(cx, |m, cx| {
        m.settings = Some(SettingsSection::General);
        cx.notify();
    });
    let visual = VisualTestContext::from_window(s.window.into(), cx);
    visual.simulate_resize(gpui::size(px(1400.), px(3200.)));
    visual.run_until_parked();
    visual
}

/// Scrolls the settings dialog until `selector` is inside it, then clicks.
fn click(visual: &mut VisualTestContext, selector: &'static str) {
    for _ in 0..40 {
        let bounds = visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is painted"));
        let at = bounds.center();
        let hidden = visual
            .debug_bounds("bot-settings-dialog")
            .map(|dialog| (dialog, at.y - dialog.center().y))
            .filter(|(dialog, off)| off.abs() > dialog.size.height / 2. - px(60.));
        let Some((dialog, off)) = hidden else {
            visual.simulate_click(at, Default::default());
            visual.run_until_parked();
            return;
        };
        let step = if off > px(0.) { px(-120.) } else { px(120.) };
        visual.simulate_event(gpui::ScrollWheelEvent {
            position: dialog.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), step)),
            ..Default::default()
        });
        visual.run_until_parked();
    }
    panic!("{selector} never scrolled into view");
}

fn show(visual: &mut VisualTestContext, overview: Overview) {
    visual.update(|window, cx| {
        desktop_view::get(cx).update(cx, |desktops, cx| {
            desktops.overview = overview;
            cx.notify();
        });
        window.refresh();
    });
    visual.run_until_parked();
}

fn saved(s: &Setup) -> native_code_core::desktops::BotWorkplace {
    let store = locked(&s.store).unwrap();
    Roster::load(&store).unwrap().get(&s.id).unwrap().workplace
}

#[gpui::test]
fn every_place_is_a_tile_and_the_choice_persists(cx: &mut TestAppContext) {
    let s = setup(cx);
    let visual = &mut open_settings(&s, docker(EngineState::Ready, true), cx);
    assert!(saved(&s).is_default(), "a new Bot inherits the default");
    for selector in [
        "bot-place-automatic",
        "bot-place-private",
        "bot-place-shared",
        "bot-place-host",
        "bot-place-sandbox",
        "bot-place-browser",
        "bot-place-off",
        "bot-place-description",
        "bot-allow-host",
        "bot-desktop-start",
    ] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector}");
    }
    // Places lay out four per flex row: equal widths, the fifth starts the
    // next row under the first column.
    let automatic = visual.debug_bounds("bot-place-automatic").unwrap();
    let mut first_row = Vec::new();
    for selector in [
        "bot-place-automatic",
        "bot-place-private",
        "bot-place-shared",
        "bot-place-host",
    ] {
        let bounds = visual.debug_bounds(selector).unwrap();
        assert_eq!(bounds.top(), automatic.top(), "{selector} top");
        assert!(
            (bounds.size.width - automatic.size.width).abs() <= px(1.),
            "{selector} width {} vs {}",
            bounds.size.width,
            automatic.size.width
        );
        first_row.push(bounds);
    }
    for pair in first_row.windows(2) {
        assert!(pair[1].left() > pair[0].left());
    }
    let sandbox = visual.debug_bounds("bot-place-sandbox").unwrap();
    assert!(sandbox.top() > automatic.top());
    assert_eq!(sandbox.left(), automatic.left());
    assert!(
        visual.debug_bounds("bot-place-default").is_none(),
        "nothing to undo while it inherits"
    );
    assert!(visual.debug_bounds("bot-host-unattended").is_none());

    click(visual, "bot-place-shared");
    assert_eq!(saved(&s).place, Some(Workplace::Shared));
    assert!(
        visual.debug_bounds("bot-allow-host").is_none(),
        "an explicit Docker choice never wanders to this PC"
    );
    click(visual, "bot-place-browser");
    assert_eq!(saved(&s).place, Some(Workplace::Browser));
    assert!(
        visual.debug_bounds("bot-desktop-state").is_none(),
        "no desktop controls for a place without a desktop"
    );
    click(visual, "bot-place-default");
    assert!(saved(&s).is_default());
}

#[gpui::test]
fn this_pc_needs_one_permission_and_a_second_for_unattended_work(cx: &mut TestAppContext) {
    let s = setup(cx);
    let visual = &mut open_settings(&s, docker(EngineState::Ready, true), cx);
    click(visual, "bot-allow-host");
    let workplace = saved(&s);
    assert!(workplace.allow_host && !workplace.host_unattended);
    assert!(workplace.host_permitted(Workplace::Automatic, false));
    assert!(!workplace.host_permitted(Workplace::Automatic, true));
    click(visual, "bot-host-unattended");
    assert!(saved(&s).host_permitted(Workplace::Automatic, true));

    // The same second question is asked for "This PC" itself.
    click(visual, "bot-place-host");
    assert!(visual.debug_bounds("bot-host-unattended").is_some());
    click(visual, "bot-host-unattended");
    assert!(!saved(&s).host_permitted(Workplace::Host, true));
    assert!(saved(&s).host_permitted(Workplace::Host, false));
}

#[gpui::test]
fn the_card_says_what_docker_is_missing(cx: &mut TestAppContext) {
    let s = setup(cx);
    let visual = &mut open_settings(&s, docker(EngineState::NotRunning, false), cx);
    click(visual, "bot-place-private");
    assert!(visual.debug_bounds("bot-place-note").is_some());
    assert!(visual.debug_bounds("bot-desktop-setup").is_some());
    assert!(visual.debug_bounds("bot-desktop-start").is_none());

    show(visual, docker(EngineState::Ready, false));
    assert!(
        visual.debug_bounds("bot-place-note").is_some(),
        "the image still has to be downloaded"
    );
    show(visual, docker(EngineState::Ready, true));
    assert!(visual.debug_bounds("bot-place-note").is_none());
    assert!(visual.debug_bounds("bot-desktop-setup").is_none());
    assert!(visual.debug_bounds("bot-desktop-start").is_some());
}

#[gpui::test]
fn a_running_desktop_shows_its_screen_buttons_and_marks(cx: &mut TestAppContext) {
    let s = setup(cx);
    let own = format!("native-code-bot-{}", s.id);
    let mut overview = docker(EngineState::Ready, true);
    overview
        .desktops
        .push(desktop(own.clone(), &s.id, ContainerState::Running));
    let visual = &mut open_settings(&s, overview.clone(), cx);
    for selector in [
        "bot-desktop-screen",
        "bot-desktop-open",
        "bot-desktop-restart",
        "bot-desktop-stop",
    ] {
        assert!(visual.debug_bounds(selector).is_some(), "{selector}");
    }
    let mark: &'static str = Box::leak(format!("bot-rail-desktop-{}", s.id).into_boxed_str());
    assert!(visual.debug_bounds(mark).is_some(), "marked in the list");
    s.manager.update(visual, |m, cx| {
        m.settings = None;
        cx.notify();
    });
    visual.run_until_parked();
    assert!(visual.debug_bounds("bot-topbar-place-running").is_some());

    // Stopped: the header keeps naming the place, without the running dot.
    overview.desktops[0].state = ContainerState::Stopped;
    show(visual, overview);
    assert!(visual.debug_bounds("bot-topbar-place").is_some());
    assert!(visual.debug_bounds("bot-topbar-place-running").is_none());
    assert!(visual.debug_bounds(mark).is_none());

    // The header's mark leads to the choice, already in view.
    click(visual, "bot-topbar-place");
    visual.run_until_parked();
    let dialog = visual.debug_bounds("bot-settings-dialog").unwrap();
    let card = visual.debug_bounds("bot-workplace").unwrap();
    assert!(
        card.top() < dialog.top() + px(120.) && card.top() > dialog.top(),
        "{card:?} in {dialog:?}"
    );
}

#[gpui::test]
fn tiles_name_the_state_of_each_desktop(cx: &mut TestAppContext) {
    let s = setup(cx);
    let label = |overview: Overview, target, cx: &mut TestAppContext| {
        cx.update(|cx| {
            let view = Desktops::install_for_test(overview, cx);
            place_state(view.read(cx), target, &s.id).0.to_string()
        })
    };
    let private = DesktopTarget::Private;
    for (state, image, expected) in [
        (EngineState::NotInstalled, false, "Docker missing"),
        (EngineState::NotRunning, true, "Docker is off"),
        (EngineState::Denied, true, "Docker problem"),
        (EngineState::Ready, false, "Needs download"),
        (EngineState::Ready, true, "Ready"),
    ] {
        assert_eq!(label(docker(state, image), private, cx), expected);
    }
    assert_eq!(label(Overview::default(), private, cx), "Checking…");
    let mut building = docker(EngineState::Ready, false);
    building.build = BuildState::Building {
        step: "1/9".into(),
        detail: String::new(),
    };
    assert_eq!(label(building, private, cx), "Downloading…");

    let mut busy = docker(EngineState::Ready, true);
    let mut shared = desktop("native-code-shared-vm".into(), "", ContainerState::Running);
    shared.queue = QueueView {
        holder: Some("Grace".into()),
        waiting: vec!["Ada".into()],
    };
    busy.desktops.push(shared);
    assert_eq!(
        label(busy.clone(), DesktopTarget::Shared, cx),
        "In use by Grace"
    );
    assert_eq!(label(busy.clone(), private, cx), "Ready");
    // The shared desktop marks only the Bot that has the screen.
    cx.update(|cx| {
        let view = Desktops::install_for_test(busy, cx);
        assert!(view.read(cx).running_for(&s.id, "Grace").is_some());
        assert!(view.read(cx).running_for(&s.id, "Ada").is_none());
    });
}

#[gpui::test]
fn inherited_places_follow_settings_but_never_this_pc(cx: &mut TestAppContext) {
    let s = setup(cx);
    s.manager.update(cx, |m, _| {
        let bot = m.roster.get(&s.id).unwrap().clone();
        m.prefs.bot_workplace = "shared".into();
        assert_eq!(m.workplace_of(&bot), Workplace::Shared);
        m.prefs.bot_workplace = "host".into();
        assert_eq!(m.workplace_of(&bot), Workplace::Automatic);
        m.prefs.bot_workplace = "from-a-newer-version".into();
        assert_eq!(m.workplace_of(&bot), Workplace::Automatic);
    });
}

#[gpui::test]
fn a_message_from_another_app_does_not_join_the_users_turn(cx: &mut TestAppContext) {
    let s = setup(cx);
    let chat = s.manager.read_with(cx, |m, _| m.chats[&s.id].clone());
    chat.update(cx, |view, cx| {
        view.busy = true;
        view.settings.unattended = false;
        let message = Message {
            id: "from-inbox".into(),
            text: "Open the calculator".into(),
            sent_at: Some(1),
            internal: false,
            unattended: true,
            error: None,
            attachments: Vec::new(),
            delegation: None,
            room: None,
            thread: None,
            mode: native_code_core::delivery::SendMode::Queue,
            delivery: native_code_core::delivery::DeliveryStatus::Queued,
            telegram: None,
        };
        assert!(!view.bot_dispatch(&message, cx));
        assert!(!view.settings.unattended);
        view.busy = false;
    });
}
