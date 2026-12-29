//! "Runs on": a Bot that lives on a machine paired in Connections, how it moves
//! there and back, and the marks that say where it is.
use super::*;
use crate::{
    desktop_view::{action, choice_tile},
    machines::{self, Paired},
};
use gpui::FontWeight;
use native_code_core::{
    agent::Handoff,
    bot::machine::BotMachine,
    remote::{REMOTE_PATH_PREFIX, parse_remote_path},
    store::RemoteProject,
};
use serde_json::json;

/// A Bot's folder on its machine and the agents installed there.
pub(super) struct Home {
    pub(super) project: RemoteProject,
    providers: Vec<Kind>,
}

impl Home {
    /// The wanted agent when that machine has it, else the first it does.
    pub(super) fn provider(&self, wanted: Option<Kind>) -> Result<Kind, String> {
        wanted
            .filter(|kind| self.providers.contains(kind))
            .or_else(|| self.providers.first().copied())
            .ok_or_else(|| {
                "This machine has no coding agent. Install and sign in to one there, such as Claude Code or Codex."
                    .into()
            })
    }
}

/// Opens a Bot's own folder on its machine. Off the interface's thread.
pub(super) fn open_home(store: &Database, bot: &Bot) -> Result<Option<Home>, String> {
    let Some(machine) = &bot.machine else {
        return Ok(None);
    };
    let client = native_code_core::remote::default_connections()?;
    let paired = client.machine_for_environment(&machine.environment_id)?;
    let described = client.request(&paired.id, "environment.describe", json!({}))?;
    let host = machines::Host::read(&machine.environment_id, &described)?;
    if !host.offers("bots") {
        return Err(format!(
            "Update Native Code on {} in Settings → Connections to run Bots there.",
            paired.name
        ));
    }
    let project = client.request(
        &paired.id,
        "bots.open",
        json!({"botId":bot.id,"name":bot.label()}),
    )?;
    Ok(Some(Home {
        project: locked(store)?.remember_remote_project(&machine.environment_id, &project)?,
        providers: host
            .providers
            .iter()
            .filter_map(|id| Kind::parse(id))
            .collect(),
    }))
}

/// A chat's settings on another machine: its accounts and models are its own.
pub(super) fn settings_there(mut settings: Settings, same_provider: bool) -> Settings {
    settings.account = Default::default();
    settings.fallback = None;
    settings.orchestrator = false;
    if !same_provider {
        settings.model = None;
        settings.effort = None;
        settings.model_settings.clear();
        settings.fast = false;
        settings.service_tier = None;
        settings.thinking = None;
    }
    settings
}

/// Tells the next chat of a thread what the one it leaves was about.
pub(super) fn hand_over(
    db: &native_code_core::store::Store,
    session: i64,
    handoff: Handoff,
) -> Result<(), String> {
    let mut settings = db.agent_settings(session)?.unwrap_or_default();
    settings.handoff = Some(handoff);
    settings.revision += 1;
    db.save_agent_settings(session, &settings)
}

fn state_of(paired: Option<&Paired>) -> (SharedString, gpui::Hsla) {
    match paired {
        None => ("Not connected".into(), status_fail()),
        Some(paired) if paired.offline() => ("Offline".into(), content(0.4)),
        Some(paired) if !paired.online() => ("Checking…".into(), content(0.4)),
        Some(paired) if paired.unfit_for_bots().is_some() => ("Needs setup".into(), status_warn()),
        Some(_) => ("Online".into(), status_ok()),
    }
}

/// Where a project is, when it is not on this computer.
pub(super) fn project_place(path: &str, cx: &mut App) -> Option<(String, String)> {
    let remote = parse_remote_path(path)?;
    let machines = machines::get(cx);
    let name = machines
        .read(cx)
        .find(&remote.environment_id)
        .map_or_else(|| "Another machine".into(), |one| one.machine.name.clone());
    Some((name, remote.host_path))
}

impl Bots {
    pub(super) fn follow_machines(&mut self, cx: &mut Context<Self>) {
        let machines = machines::get(cx);
        self.observations.push(cx.observe(&machines, |this, _, cx| {
            this.machines_changed(cx);
            cx.notify();
        }));
        self.watch_machines(cx);
    }

    fn watch_machines(&self, cx: &mut Context<Self>) {
        let needed = self.prefs.bots
            && (self.settings.is_some()
                || self
                    .roster
                    .bots
                    .iter()
                    .any(|bot| !bot.archived && bot.machine.is_some()));
        machines::get(cx).update(cx, |machines, cx| machines.watch("bots", needed, cx));
    }

    /// Picks up what Bots left running, or waiting, on machines that answer.
    fn machines_changed(&mut self, cx: &mut Context<Self>) {
        let mut waiting = Vec::new();
        for bot in self.roster.bots.iter().filter(|bot| !bot.archived) {
            if bot.machine.is_none() || self.machine_problem(bot, cx).is_some() {
                continue;
            }
            for thread in bot.live_threads() {
                let key = chat_key(&bot.id, &thread.id);
                let due = thread.is_main()
                    || thread.status == native_code_core::bot::ThreadStatus::Working
                    || !thread.pending_reports.is_empty()
                    || bot
                        .outbox
                        .iter()
                        .any(|message| bot.message_thread(message) == thread.id);
                if due && !self.chats.contains_key(&key) {
                    waiting.push(key);
                }
            }
        }
        for key in waiting {
            self.ensure_chat(&key, cx);
        }
    }

    /// Why a Bot cannot work on its machine now. `None` for this computer.
    pub(super) fn machine_problem(&self, bot: &Bot, cx: &mut App) -> Option<String> {
        let machine = bot.machine.as_ref()?;
        let machines = machines::get(cx);
        let machines = machines.read(cx);
        match machines.find(&machine.environment_id) {
            Some(paired) => paired.unfit_for_bots(),
            None if !machines.loaded => None,
            None => Some(format!(
                "{} is not in Settings → Connections any more. Add it again, or choose where {} runs.",
                machine.name,
                bot.label()
            )),
        }
    }

    pub(super) fn machine_ready(&self, bot: &Bot, cx: &mut App) -> bool {
        let Some(environment) = bot.environment() else {
            return true;
        };
        let machines = machines::get(cx);
        machines
            .read(cx)
            .find(environment)
            .is_some_and(|paired| paired.online() && paired.unfit_for_bots().is_none())
    }

    /// Moves a Bot to another computer. Its soul, memory and habits come along;
    /// each chat stays where it happened and hands over what it was about.
    pub(crate) fn move_bot(
        &mut self,
        id: &str,
        environment: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.roster.get(id).cloned() else {
            return;
        };
        if bot.environment() == environment.as_deref() {
            return;
        }
        if self.bot_busy(id, cx) || self.running.values().any(|run| run.bot == id) {
            self.error = Some(format!(
                "{} is working. Wait until it finishes, or stop it, and then move it.",
                bot.label()
            ));
            cx.notify();
            return;
        }
        let machine = match &environment {
            None => None,
            Some(environment) => {
                let machines = machines::get(cx);
                let Some(paired) = machines.read(cx).find(environment).cloned() else {
                    return;
                };
                Some(BotMachine {
                    environment_id: environment.clone(),
                    name: paired.machine.name,
                    ..Default::default()
                })
            }
        };
        let mut handoffs = Vec::new();
        let mut unread = Vec::new();
        for thread in bot.live_threads() {
            let Some(session) = bot.thread_session(&thread.id) else {
                continue;
            };
            match self.chats.get(&chat_key(id, &thread.id)) {
                Some(chat) => {
                    let chat = chat.read(cx);
                    handoffs.push((
                        thread.id.clone(),
                        chat.summary.provider.clone(),
                        bot::rotation_brief(chat.bot_rows(cx)),
                    ));
                }
                None if session > 0 => unread.push((thread.id.clone(), session)),
                None => {}
            }
        }
        let store = self.store.clone();
        let work = cx.background_executor().spawn(async move {
            let db = locked(&store)?;
            for (thread, session) in unread {
                if let Some(summary) = db.bot_session(session)? {
                    let brief = bot::rotation_brief(&db.load(session)?.rows);
                    handoffs.push((thread, summary.provider, brief));
                }
            }
            Ok::<_, String>(handoffs)
        });
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            let handoffs = work.await;
            let _ = this.update(cx, |this, cx| match handoffs {
                Ok(handoffs) => this.settle_move(&id, machine, handoffs, cx),
                Err(error) => {
                    this.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn settle_move(
        &mut self,
        id: &str,
        machine: Option<BotMachine>,
        handoffs: Vec<(String, String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.bot_busy(id, cx) {
            return;
        }
        let keys: Vec<String> = self.bot_chats(id).map(|(key, _)| key.clone()).collect();
        for key in keys {
            self.chats.remove(&key);
            self.inflight.remove(&key);
            self.loading_chats.remove(&key);
        }
        let Some(bot) = self.roster.get_mut(id) else {
            return;
        };
        bot.move_to(machine);
        for (thread, from, brief) in handoffs {
            if !brief.trim().is_empty() {
                bot.hand_over(
                    &thread,
                    Handoff {
                        from,
                        brief,
                        ..Default::default()
                    },
                );
            }
        }
        self.error = None;
        self.watch_machines(cx);
        self.save(cx);
        let selected = self.selected_key(id);
        self.ensure_chat(id, cx);
        self.ensure_chat(&selected, cx);
        self.changed(cx);
    }

    fn set_machine(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut BotMachine),
        cx: &mut Context<Self>,
    ) {
        if let Some(machine) = self.roster.get_mut(id).and_then(|bot| bot.machine.as_mut()) {
            change(machine);
        }
        self.configure_chat(id, cx);
        self.save(cx);
        self.changed(cx);
    }

    pub(super) fn runs_on_card(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        self.watch_machines(cx);
        let machines = machines::get(cx);
        let paired = machines.read(cx).paired.clone();
        let here = bot.environment();
        let mut tiles = vec![
            choice_tile(
                "bot-runs-here".into(),
                "This computer",
                "laptop",
                here.is_none(),
                Some(("Ready".into(), status_ok())),
            )
            .on_click(cx.listener({
                let id = bot.id.clone();
                move |this, _, _, cx| this.move_bot(&id, None, cx)
            }))
            .into_any_element(),
        ];
        for one in &paired {
            let environment = one.machine.environment_id.clone();
            let id = bot.id.clone();
            tiles.push(
                choice_tile(
                    format!("bot-runs-on-{environment}"),
                    &one.machine.name,
                    "desktop",
                    here == Some(environment.as_str()),
                    Some(state_of(Some(one))),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.move_bot(&id, Some(environment.clone()), cx);
                }))
                .into_any_element(),
            );
        }
        if let Some(machine) = bot.machine.as_ref().filter(|machine| {
            !paired
                .iter()
                .any(|one| one.machine.environment_id == machine.environment_id)
        }) {
            tiles.push(
                choice_tile(
                    "bot-runs-on-missing".into(),
                    &machine.name,
                    "desktop",
                    true,
                    Some(state_of(None)),
                )
                .into_any_element(),
            );
        }
        let about = match &bot.machine {
            None => format!(
                "{} works on this computer, while Native Code is open.",
                bot.label()
            ),
            Some(machine) => format!(
                "{} lives on {}: its shell, files, Git and browser are that machine's. It keeps working when you close Native Code here.",
                bot.label(),
                machine.name
            ),
        };
        let line = |text: String| {
            div()
                .px_1()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.55))
                .child(text)
        };
        let mut card = div()
            .id("bot-runs-on")
            .debug_selector(|| "bot-runs-on".into())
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
                    .id("bot-computers")
                    .role(Role::RadioGroup)
                    .aria_label(format!("The computer {} runs on", bot.label()))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(crate::primitives::grid_rows(tiles, 4, px(8.))),
            )
            .child(line(about));
        if let Some(problem) = self.machine_problem(bot, cx) {
            card = card.child(
                div()
                    .debug_selector(|| "bot-machine-problem".into())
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
                    .child(div().flex_1().min_w_0().child(problem)),
            );
        }
        if let Some(machine) = &bot.machine {
            if let Some(path) = machine.workspace.as_deref().and_then(parse_remote_path) {
                card = card.child(line(format!("Its folder there: {}", path.host_path)));
            }
            let computer_off = machines
                .read(cx)
                .find(&machine.environment_id)
                .and_then(|one| one.host.as_ref())
                .is_some_and(|host| !host.allows_computer);
            card = card.child(self.permission(
                "bot-machine-computer",
                (
                    "See and control its desktop",
                    if computer_off {
                        "Computer Use is off on that machine. Allow it in Settings → Connections too."
                    } else {
                        "Its apps, windows, mouse and keyboard, through Computer Use."
                    },
                ),
                machine.allow_computer,
                {
                    let (id, on) = (bot.id.clone(), machine.allow_computer);
                    cx.listener(move |this, _, _, cx| {
                        this.set_machine(&id, |machine| machine.allow_computer = !on, cx);
                    })
                },
            ));
            if machine.allow_computer {
                card = card.child(self.permission(
                    "bot-machine-unattended",
                    (
                        "Also when nobody is there",
                        "Heartbeats, habits, automations, webhooks and other Bots could then use its apps and open windows.",
                    ),
                    machine.computer_unattended,
                    {
                        let (id, on) = (bot.id.clone(), machine.computer_unattended);
                        cx.listener(move |this, _, _, cx| {
                            this.set_machine(&id, |machine| machine.computer_unattended = !on, cx);
                        })
                    },
                ));
            }
        }
        if let Some(machine) = &bot.machine {
            card = card.child(self.permission(
                "bot-machine-this-pc",
                (
                    "Use this computer's screen when you are here",
                    "Only while you chat with it, Computer Use is on here, and neither its machine nor its own desktop can be used.",
                ),
                machine.allow_this_pc,
                {
                    let (id, on) = (bot.id.clone(), machine.allow_this_pc);
                    cx.listener(move |this, _, _, cx| {
                        this.set_machine(&id, |machine| machine.allow_this_pc = !on, cx);
                    })
                },
            ));
            let dated = machines
                .read(cx)
                .find(&machine.environment_id)
                .and_then(|one| one.host.as_ref())
                .is_some_and(|host| host.offers("bots") && !host.offers("bridge.tools"));
            if dated {
                let note = format!(
                    "Update Native Code on {} in Settings → Connections so {} can use your Vault, sandboxes, images and MCP servers there.",
                    machine.name,
                    bot.label()
                );
                card = card.child(
                    div()
                        .debug_selector(|| "bot-machine-dated".into())
                        .child(line(note)),
                );
            }
        }
        card.child(
            div().flex().child(
                action(
                    "bot-machine-connections",
                    if paired.is_empty() {
                        "Add a Mac or Linux machine…"
                    } else {
                        "Manage machines…"
                    },
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_app_settings(crate::settings::Section::Connections, window, cx);
                })),
            ),
        )
        .into_any_element()
    }

    /// The chat header's mark for a Bot that runs on another machine.
    pub(super) fn machine_chip(&self, bot: &Bot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let machine = bot.machine.as_ref()?;
        let machines = machines::get(cx);
        let (state, tone) = state_of(machines.read(cx).find(&machine.environment_id));
        let label = format!("Runs on: {} · {state}", machine.name);
        let spoken = label.clone();
        Some(
            div()
                .id("bot-topbar-machine")
                .debug_selector(|| "bot-topbar-machine".into())
                .role(Role::Button)
                .aria_label(spoken)
                .focusable()
                .tab_stop(true)
                .focus_visible(|s| s.border_color(content(0.8)))
                .border_1()
                .border_color(gpui::transparent_black())
                .cursor_pointer()
                .h(px(28.))
                .max_w(px(180.))
                .px_2()
                .rounded_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .hover(|s| s.bg(content(0.1)))
                .child(div().size(px(6.)).flex_shrink_0().rounded_full().bg(tone))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(content(0.65))
                        .child(machine.name.clone()),
                )
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::shell::icon_rail::RailTooltip(label.clone()))
                        .into()
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings = Some(SettingsSection::General);
                    this.show_workplace();
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// The Bots list's mark: its machine, or its desktop on this computer.
    pub(super) fn computer_mark(&self, bot: &Bot, cx: &mut Context<Self>) -> Option<AnyElement> {
        if bot.machine.is_some() {
            self.machine_mark(bot, cx)
        } else {
            self.workplace_mark(bot, cx)
        }
    }

    fn machine_mark(&self, bot: &Bot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let machine = bot.machine.as_ref()?;
        let machines = machines::get(cx);
        let (state, tone) = state_of(machines.read(cx).find(&machine.environment_id));
        let label = format!("{} · {state}", machine.name);
        let id = bot.id.clone();
        Some(
            div()
                .id(SharedString::from(format!("bot-rail-machine-{id}")))
                .debug_selector(move || format!("bot-rail-machine-{id}"))
                .flex_shrink_0()
                .child(icon("desktop", 12.).text_color(tone))
                .tooltip(move |_, cx| {
                    cx.new(|_| crate::shell::icon_rail::RailTooltip(label.clone()))
                        .into()
                })
                .into_any_element(),
        )
    }

    /// The profile's line about it.
    pub(super) fn profile_machine(&self, bot: &Bot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let machine = bot.machine.as_ref()?;
        let machines = machines::get(cx);
        let (state, tone) = state_of(machines.read(cx).find(&machine.environment_id));
        Some(
            div()
                .debug_selector(|| "bot-profile-machine".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon("desktop", 15.).flex_shrink_0().text_color(tone))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(10.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.4))
                                .child("Runs on"),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(content(0.85))
                                .child(format!("{} · {state}", machine.name)),
                        ),
                )
                .when(
                    self.active.as_deref() == Some(&bot.id) && !bot.archived,
                    |d| {
                        d.child(
                            action("bot-profile-machine-change", "Change", false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.profile = None;
                                    this.settings = Some(SettingsSection::General);
                                    this.show_workplace();
                                    cx.notify();
                                }),
                            ),
                        )
                    },
                )
                .into_any_element(),
        )
    }

    /// Picks a folder on the machine a Bot runs on.
    pub(super) fn browse_machine(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(environment) = self
            .roster
            .get(id)
            .and_then(|bot| bot.environment().map(str::to_owned))
        else {
            return;
        };
        let (owner, id) = (self.owner.clone(), id.to_owned());
        window.defer(cx, move |window, cx| {
            let _ = owner.update(cx, |shell, cx| {
                shell.pick_bot_folder(id, environment, window, cx);
            });
        });
    }
}

pub(super) fn is_remote(path: &str) -> bool {
    path.starts_with(REMOTE_PATH_PREFIX)
}

/// Where this computer's own tools, such as GitHub's, run for a Bot.
pub(super) fn local_folder(bot: &Bot, root: &std::path::Path) -> String {
    if bot.machine.is_some() {
        return root.to_string_lossy().into_owned();
    }
    bot.project(root, None)
        .unwrap_or_else(|_| bot.workspace(root).to_string_lossy().into_owned())
}

/// A conversation's rows. One on a machine is read without holding the store.
pub(super) fn rows(
    store: &Database,
    session: i64,
) -> Result<Vec<native_code_core::transcript::Row>, String> {
    let remote = {
        let db = locked(store)?;
        match db.remote_session(session)? {
            Some(remote) => remote,
            None => return Ok(db.load(session)?.rows),
        }
    };
    Ok(remote.transcript()?.rows)
}

/// Deletes a conversation wherever it is, without holding the store meanwhile.
pub(super) fn delete(store: &Database, session: i64) -> Result<(), String> {
    let remote = {
        let mut db = locked(store)?;
        match db.remote_session(session)? {
            Some(remote) => remote,
            None => return db.delete(session),
        }
    };
    remote.tell("sessions.delete", json!({}))?;
    locked(store)?.forget_remote_session(session)
}
