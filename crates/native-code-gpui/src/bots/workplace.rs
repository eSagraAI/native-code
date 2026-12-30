//! "Where Ada works": the choice of a Bot's desktop in its settings, and the
//! quiet marks of it in the chat header, the Bots list and the profile.
use super::*;
use crate::desktop_view::{self, Desktops, action, container_tone, docker_state, place_state};
use gpui::FontWeight;
use native_code_core::desktops::{
    self, BotWorkplace, BuildState, DesktopTarget, DockerReadiness, EngineState, PolicyInput,
    Workplace,
};

/// The desktop a place starts with: Automatic prefers the Bot's own.
fn docker_target(place: Workplace) -> Option<DesktopTarget> {
    match place {
        Workplace::Automatic | Workplace::Private => Some(DesktopTarget::Private),
        Workplace::Shared => Some(DesktopTarget::Shared),
        _ => None,
    }
}

fn default_place(prefs: &crate::settings::Preferences) -> Workplace {
    Workplace::from_id(&prefs.bot_workplace)
        .unwrap_or_default()
        .as_default()
}

/// The names of the connected sandbox providers.
fn sandbox_providers() -> Vec<String> {
    native_code_core::sandbox::global()
        .map(|service| {
            service
                .providers()
                .into_iter()
                .filter(|provider| provider.enabled && provider.has_key)
                .map(|provider| provider.label)
                .collect()
        })
        .unwrap_or_default()
}

impl Bots {
    pub(crate) fn set_workplace(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut BotWorkplace),
        cx: &mut Context<Self>,
    ) {
        if let Some(bot) = self.roster.get_mut(id) {
            change(&mut bot.workplace);
        }
        self.configure_chat(id, cx);
        self.save(cx);
        self.changed(cx);
        cx.notify();
    }

    pub(super) fn workplace_of(&self, bot: &Bot) -> Workplace {
        bot.workplace.effective(default_place(&self.prefs))
    }

    /// Why something the user may expect at this place is missing.
    fn workplace_notes(&self, bot: &Bot, desktops: &Desktops, sandbox: bool) -> Vec<String> {
        let capabilities = crate::runtime::read_store(&self.store)
            .lock()
            .map(|store| store.resolve_bot_capabilities(bot))
            .unwrap_or_else(|_| {
                native_code_core::capabilities::resolve(
                    native_code_core::capabilities::global(),
                    Default::default(),
                    Some(bot.capabilities),
                )
            });
        let overview = &desktops.overview;
        let docker = match overview.engine.problem() {
            Some(problem) => DockerReadiness::Unavailable(problem.into()),
            None if overview.engine.state == EngineState::Ready && overview.image.is_none() => {
                DockerReadiness::Unavailable(desktops::IMAGE_MISSING.into())
            }
            None => DockerReadiness::Ready,
        };
        desktops::plan(&PolicyInput {
            bot: bot.workplace,
            default: default_place(&self.prefs),
            capabilities,
            unattended: false,
            docker,
            sandbox_connected: sandbox,
            private_full: false,
        })
        .notes
    }

    pub(super) fn workplace_card(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let entity = desktop_view::get(cx);
        let desktops = entity.read(cx);
        let place = self.workplace_of(bot);
        let inherited = bot.workplace.place.is_none();
        let providers = sandbox_providers();
        let computer = native_code_core::capabilities::global().computer;
        let host_ready = native_code_core::computer::platform_supported();

        let mut tiles = Vec::new();
        for option in Workplace::ALL {
            let state = match option {
                Workplace::Automatic if inherited && place == option => {
                    Some(("Default".into(), content(0.4)))
                }
                Workplace::Automatic | Workplace::Off => None,
                Workplace::Private => Some(place_state(desktops, DesktopTarget::Private, &bot.id)),
                Workplace::Shared => Some(place_state(desktops, DesktopTarget::Shared, &bot.id)),
                Workplace::Host if !host_ready => Some(("Not available here".into(), content(0.4))),
                Workplace::Host if computer => Some(("Ready".into(), status_ok())),
                Workplace::Host => Some(("Computer Use off".into(), content(0.4))),
                Workplace::Sandbox => Some(match providers.first() {
                    Some(name) => (name.clone().into(), status_ok()),
                    None => ("Not connected".into(), content(0.4)),
                }),
                Workplace::Browser => Some(("Built in".into(), status_ok())),
            };
            let id = bot.id.clone();
            tiles.push(
                desktop_view::tile(
                    format!("bot-place-{}", option.id()),
                    option,
                    place == option,
                    state,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_workplace(&id, |workplace| workplace.place = Some(option), cx);
                })),
            );
        }

        let mut card = div()
            .id("bot-workplace")
            .debug_selector(|| "bot-workplace".into())
            .rounded_xl()
            .border_1()
            .border_color(content(0.04))
            .bg(content(0.02))
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id("bot-places")
                    .role(Role::RadioGroup)
                    .aria_label(format!("Where {} works", bot.label()))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(crate::primitives::grid_rows(tiles, 4, px(8.))),
            )
            .child(
                div()
                    .id("bot-place-description")
                    .debug_selector(|| "bot-place-description".into())
                    .px_1()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.55))
                    .child(desktops::describe(
                        place,
                        &bot.label(),
                        bot.workplace.allow_host,
                    )),
            );
        for note in self.workplace_notes(bot, desktops, !providers.is_empty()) {
            card = card.child(
                div()
                    .debug_selector(|| "bot-place-note".into())
                    .px_1()
                    .flex()
                    .items_start()
                    .gap_2()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.7))
                    .child(
                        div().pt(px(2.)).child(
                            icon("alert-circle", 13.)
                                .flex_shrink_0()
                                .text_color(status_warn()),
                        ),
                    )
                    .child(div().flex_1().min_w_0().child(note)),
            );
        }
        if let Some(target) = docker_target(place) {
            card = card.child(self.desktop_controls(bot, target, cx));
        }
        let host_choice =
            place == Workplace::Host || (place == Workplace::Automatic && bot.workplace.allow_host);
        if place == Workplace::Automatic {
            card = card.child(self.permission(
                "bot-allow-host",
                (
                    "Use this PC when no desktop is available",
                    "Only as a last resort, through Computer Use and in the background.",
                ),
                bot.workplace.allow_host,
                {
                    let (id, on) = (bot.id.clone(), bot.workplace.allow_host);
                    cx.listener(move |this, _, _, cx| {
                        this.set_workplace(&id, |workplace| workplace.allow_host = !on, cx);
                    })
                },
            ));
        }
        if host_choice {
            card = card.child(self.permission(
                "bot-host-unattended",
                (
                    "Also when nobody is there",
                    "Heartbeats, habits, automations, webhooks and other Bots could then use your apps and open windows.",
                ),
                bot.workplace.host_unattended,
                {
                    let (id, on) = (bot.id.clone(), bot.workplace.host_unattended);
                    cx.listener(move |this, _, _, cx| {
                        this.set_workplace(&id, |workplace| workplace.host_unattended = !on, cx);
                    })
                },
            ));
        }
        if !inherited {
            let id = bot.id.clone();
            card = card.child(
                div().flex().child(
                    action(
                        "bot-place-default",
                        format!("Use the default ({})", default_place(&self.prefs).label()),
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_workplace(&id, |workplace| workplace.place = None, cx);
                    })),
                ),
            );
        }
        card.into_any_element()
    }

    pub(super) fn permission(
        &self,
        id: &'static str,
        (label, description): (&'static str, &'static str),
        on: bool,
        toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        div()
            .px_1()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .text_color(content(0.9))
                            .child(label),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.4))
                            .child(description),
                    ),
            )
            .child(
                div()
                    .id(id)
                    .debug_selector(move || id.into())
                    .role(Role::Switch)
                    .aria_label(label)
                    .aria_selected(on)
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|s| s.border_color(content(0.8)))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .w(px(36.))
                    .h(px(20.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(if on { accent_color() } else { content(0.2) })
                    .child(
                        div()
                            .size(px(16.))
                            .mt(px(1.))
                            .ml(px(if on { 17. } else { 1. }))
                            .rounded_full()
                            .bg(if on && accent_is_neutral() && !is_light() {
                                gpui::black()
                            } else {
                                gpui::white()
                            }),
                    )
                    .on_click(toggle),
            )
            .into_any_element()
    }

    /// State, picture and buttons of the desktop behind the chosen place.
    fn desktop_controls(
        &self,
        bot: &Bot,
        target: DesktopTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = desktop_view::get(cx);
        let desktops = entity.read(cx);
        let overview = &desktops.overview;
        let name = desktops.container(target, &bot.id);
        let busy = desktops.busy(&name);
        let error = desktops.error(&name).map(str::to_owned);
        let ready = overview.engine.state == EngineState::Ready && overview.image.is_some();
        let desktop = overview.find(&name).cloned();
        let up = ready
            && desktop
                .as_ref()
                .is_some_and(|desktop| desktop.state.is_up());
        let (state, tone) = match (&desktop, busy) {
            (_, Some(busy)) => (busy.to_owned(), status_warn()),
            (Some(desktop), _) if ready => (
                desktop.state.label().to_owned(),
                container_tone(desktop.state),
            ),
            _ if ready => ("Starts when needed".to_owned(), content(0.4)),
            _ => {
                let (label, tone) = docker_state(overview);
                (label.to_owned(), tone)
            }
        };
        let mut line = state;
        if let Some(desktop) = desktop.as_ref().filter(|_| up) {
            if let Some(holder) = &desktop.queue.holder {
                line.push_str(&format!(" · {holder} is using it"));
            }
            if !desktop.queue.waiting.is_empty() {
                line.push_str(&format!(" · waiting: {}", desktop.queue.waiting.join(", ")));
            }
        }
        let picture = desktops.picture(&name);
        let mut buttons = Vec::new();
        if up {
            for (id, label) in [("open", "Open"), ("restart", "Restart"), ("stop", "Stop")] {
                let name = name.clone();
                let blocked = busy.is_some()
                    || (id == "open" && !desktop.as_ref().is_some_and(|desktop| desktop.can_view));
                buttons.push(
                    action(format!("bot-desktop-{id}"), label, blocked)
                        .when(!blocked, |d| {
                            d.on_click(cx.listener(move |_, _, _, cx| {
                                let name = name.clone();
                                desktop_view::get(cx).update(cx, |desktops, cx| match id {
                                    "open" => desktops.open(name, cx),
                                    "restart" => desktops.restart(name, cx),
                                    _ => desktops.stop(name, cx),
                                });
                            }))
                        })
                        .into_any_element(),
                );
            }
        } else if ready {
            let bot = bot.id.clone();
            buttons.push(
                action("bot-desktop-start", "Start now", busy.is_some())
                    .when(busy.is_none(), |d| {
                        d.on_click(cx.listener(move |_, _, _, cx| {
                            let bot = bot.clone();
                            desktop_view::get(cx)
                                .update(cx, |desktops, cx| desktops.start(target, bot, cx));
                        }))
                    })
                    .into_any_element(),
            );
        } else if overview.checked {
            let label = if matches!(overview.build, BuildState::Building { .. }) {
                "See progress"
            } else {
                "Set up…"
            };
            buttons.push(
                action("bot-desktop-setup", label, false)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_desktop_settings(window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if up {
            let look = name.clone();
            entity.update(cx, |desktops, cx| desktops.look(&look, cx));
        }
        let open = name.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(up, |d| {
                d.child(
                    div()
                        .id("bot-desktop-screen")
                        .debug_selector(|| "bot-desktop-screen".into())
                        .role(Role::Button)
                        .aria_label("Open this desktop")
                        .cursor_pointer()
                        .child(desktop_view::screen(picture, "Loading the screen…"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            desktop_view::open(open.clone(), cx);
                        })),
                )
            })
            .child(
                div()
                    .px_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(tone))
                    .child(
                        div()
                            .debug_selector(|| "bot-desktop-state".into())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.65))
                            .child(line),
                    )
                    .children(buttons),
            )
            .when_some(error, |d, error| {
                d.child(
                    div()
                        .debug_selector(|| "bot-desktop-error".into())
                        .px_1()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(status_fail())
                        .child(error),
                )
            })
            .into_any_element()
    }

    fn open_desktop_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_app_settings(crate::settings::Section::Desktops, window, cx);
    }

    pub(super) fn open_app_settings(
        &mut self,
        section: crate::settings::Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings = None;
        cx.notify();
        let owner = self.owner.clone();
        // The shell is the caller further up; it opens Settings afterwards.
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |shell, cx| {
                shell.open_settings(section, window, cx);
            });
        });
    }

    /// The chat header's mark: where this Bot works, lit while its desktop runs.
    pub(super) fn workplace_chip(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let place = self.workplace_of(bot);
        let entity = desktop_view::get(cx);
        let running = entity
            .read(cx)
            .running_for(&bot.id, &bot.label())
            .map(|desktop| (desktop.shared, desktop.state));
        let glyph = match running {
            Some((true, _)) => Workplace::Shared,
            Some((false, _)) => Workplace::Private,
            None => place,
        };
        let label = match running {
            Some((shared, state)) => format!(
                "Works in: {} · {}",
                match place {
                    Workplace::Automatic if shared => "Automatic, shared desktop",
                    Workplace::Automatic => "Automatic, private desktop",
                    _ => place.label(),
                },
                state.label().to_lowercase()
            ),
            None => format!("Works in: {}", place.label()),
        };
        let spoken = label.clone();
        div()
            .id("bot-topbar-place")
            .debug_selector(|| "bot-topbar-place".into())
            .role(Role::Button)
            .aria_label(spoken)
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.border_color(content(0.8)))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .size(px(28.))
            .relative()
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(content(0.1)))
            .child(
                icon(desktop_view::place_icon(glyph), 15.)
                    .text_color(content(if running.is_some() { 0.85 } else { 0.5 })),
            )
            .when_some(running, |d, (_, state)| {
                d.child(
                    div()
                        .debug_selector(|| "bot-topbar-place-running".into())
                        .absolute()
                        .right(px(3.))
                        .bottom(px(3.))
                        .size(px(7.))
                        .rounded_full()
                        .border_1()
                        .border_color(chat_surface())
                        .bg(container_tone(state)),
                )
            })
            .tooltip(move |_, cx| {
                cx.new(|_| crate::shell::icon_rail::RailTooltip(label.clone()))
                    .into()
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.settings = Some(SettingsSection::General);
                this.show_workplace();
                cx.notify();
            }))
            .into_any_element()
    }

    /// Opens the settings already scrolled to the choice.
    pub(super) fn show_workplace(&mut self) {
        self.settings_scroll = gpui::ScrollHandle::new();
        self.settings_to_workplace = true;
    }

    /// The Bots list's mark: only while the Bot has a desktop up.
    pub(super) fn workplace_mark(&self, bot: &Bot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let entity = desktop_view::get(cx);
        let desktops = entity.read(cx);
        let desktop = desktops.running_for(&bot.id, &bot.label())?;
        let place = if desktop.shared {
            Workplace::Shared
        } else {
            Workplace::Private
        };
        let id = bot.id.clone();
        Some(
            div()
                .debug_selector(move || format!("bot-rail-desktop-{id}"))
                .flex_shrink_0()
                .child(
                    icon(desktop_view::place_icon(place), 12.)
                        .text_color(container_tone(desktop.state)),
                )
                .into_any_element(),
        )
    }

    /// The profile's line about it; the choice itself lives in the settings.
    pub(super) fn profile_workplace(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let place = self.workplace_of(bot);
        let entity = desktop_view::get(cx);
        let detail = match docker_target(place) {
            Some(target) => place_state(entity.read(cx), target, &bot.id).0,
            None => SharedString::default(),
        };
        let usable = self.active.as_deref() == Some(&bot.id) && !bot.archived;
        div()
            .debug_selector(|| "bot-profile-workplace".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                icon(desktop_view::place_icon(place), 15.)
                    .flex_shrink_0()
                    .text_color(content(0.6)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.4))
                            .child("Works in"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.85))
                            .child(if detail.is_empty() {
                                place.label().to_owned()
                            } else {
                                format!("{} · {detail}", place.label())
                            }),
                    ),
            )
            .when(usable, |d| {
                d.child(
                    action("bot-profile-place", "Change", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.profile = None;
                            this.settings = Some(SettingsSection::General);
                            this.show_workplace();
                            cx.notify();
                        },
                    )),
                )
            })
            .into_any_element()
    }
}
