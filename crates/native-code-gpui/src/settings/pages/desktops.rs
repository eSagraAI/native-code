//! Settings → Bot desktops: Docker, the desktop image, where Bots work by
//! default, the limits of each desktop and the desktops that exist.
use crate::{
    desktop_view::{self, container_tone, docker_state},
    settings::{
        Section, SettingsView,
        widgets::{
            Choice as MenuChoice, confirm, empty, icon_action, note, primary_button,
            secondary_button, status_badge, titled,
        },
    },
    theme::*,
};
use gpui::{AnyElement, Context, SharedString, Subscription, div, prelude::*, px};
use native_code_core::desktops::{
    self, BuildState, DesktopTarget, DesktopView, EngineState, Workplace,
};

#[derive(Default)]
pub(crate) struct DesktopsState {
    /// The desktop whose deletion waits for a second click.
    pub(in crate::settings) confirm: Option<String>,
    watch: Option<Subscription>,
}

fn choices(values: &[(u32, &str)], current: u32, unit: &str) -> Vec<Choice> {
    let mut all: Vec<(u32, String)> = values
        .iter()
        .map(|(value, label)| (*value, (*label).to_owned()))
        .collect();
    // A value set by hand stays visible instead of reading as another one.
    if !all.iter().any(|(value, _)| *value == current) {
        all.push((current, format!("{current} {unit}")));
        all.sort_by_key(|(value, _)| *value);
    }
    all.into_iter()
        .map(|(value, label)| (value.to_string(), label.into(), None))
        .collect()
}
type Choice = (String, SharedString, Option<AnyElement>);

impl SettingsView {
    pub(in crate::settings) fn watch_desktops(&mut self, cx: &mut Context<Self>) {
        self.desktops.confirm = None;
        if self.section != Section::Desktops {
            self.desktops.watch = None;
            return;
        }
        let desktops = desktop_view::get(cx);
        desktops.read(cx).refresh();
        self.desktops.watch = Some(cx.observe(&desktops, |_, _, cx| cx.notify()));
    }

    pub(super) fn desktops_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let mut page = Vec::new();

        let places = Workplace::DEFAULTS
            .into_iter()
            .map(|place| {
                (
                    place.id().to_owned(),
                    SharedString::from(place.label()),
                    Some(icon(desktop_view::place_icon(place), 14.).into_any_element()),
                )
            })
            .collect();
        let place = Workplace::from_id(&p.bot_workplace)
            .unwrap_or_default()
            .as_default();
        let place_select = self.select(
            "bot-workplace",
            "Where Bots work",
            place.id(),
            places,
            Some(192.),
            cx,
            |this, value, cx| this.update(cx, |p| p.bot_workplace = value),
        );
        let on = p.bot_desktops_enabled;
        let mut rows = vec![
            self.row(
                Some("bot-workplace"),
                true,
                titled(
                    "Where Bots work",
                    "Each Bot can choose its own place. This PC is never the default: you allow it Bot by Bot.",
                ),
                Some(desktops::describe(place, "A Bot", false).into()),
                vec![place_select],
            ),
            self.toggle_row(
                "bot-desktops-enabled",
                false,
                "Bot desktops",
                Some("Linux desktops in Docker, apart from your screen."),
                on,
                cx,
                |p, on| p.bot_desktops_enabled = on,
            ),
        ];
        let full_input = self.toggle(
            "bot-desktop-full-input",
            "Full input inside Bot desktops",
            p.bot_desktop_full_input,
            !on,
            cx,
            |this, on, cx| this.update(cx, |p| p.bot_desktop_full_input = on),
        );
        rows.push(self.row(
            Some("bot-desktop-full-input"),
            false,
            titled(
                "Full keyboard and mouse",
                "Shortcuts, scrolling and free pointer moves inside a Bot desktop. Without it, Bots click and type by element name. Never your own screen.",
            ),
            None,
            vec![full_input],
        ));
        let reset = self.toggle(
            "bot-desktop-reset",
            "Clear the shared desktop between Bots",
            p.bot_desktop_reset,
            !on,
            cx,
            |this, on, cx| this.update(cx, |p| p.bot_desktop_reset = on),
        );
        rows.push(self.row(
            Some("bot-desktop-reset"),
            false,
            titled(
                "Clear the shared desktop between Bots",
                "Closes one Bot's apps before another takes the screen.",
            ),
            None,
            vec![reset],
        ));
        page.push(self.lead(rows));
        page.push(self.desktops_list(cx));
        page.push(self.desktops_engine(cx));
        page.push(self.desktops_limits(cx));
        page.push(self.desktops_activity(cx));
        page
    }

    fn desktops_engine(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let desktops = desktop_view::get(cx);
        let view = desktops.read(cx);
        let overview = &view.overview;
        let engine = &overview.engine;
        let ready = engine.state == EngineState::Ready;
        let engine_line: SharedString = match engine.problem() {
            Some(problem) => problem.into(),
            None if ready => format!("Version {}", engine.version).into(),
            None => "Looking for Docker…".into(),
        };
        let (engine_label, engine_tone) = if ready {
            ("Running", status_ok())
        } else {
            docker_state(overview)
        };
        let mut rows = vec![self.row(
            Some("desktop-engine"),
            true,
            "Docker",
            Some(engine_line),
            vec![
                status_badge(engine_label, engine_tone, false),
                icon_action(
                    "desktops-check",
                    "Check Docker again",
                    "refresh",
                    28.,
                    14.,
                    0.55,
                    false,
                )
                    .debug_selector(|| "settings-desktops-check".into())
                    .on_click(cx.listener(|_, _, _, cx| {
                        desktop_view::get(cx).read(cx).refresh();
                    }))
                    .into_any_element(),
            ],
        )];
        let building = matches!(overview.build, BuildState::Building { .. });
        let image_line: SharedString = match (&overview.build, &overview.image) {
            (BuildState::Building { step, detail }, _) if detail.is_empty() => {
                format!("{step}…").into()
            }
            (BuildState::Building { step, detail }, _) => {
                format!("{step} · {}", detail.chars().take(90).collect::<String>()).into()
            }
            (BuildState::Failed(error), _) => error.clone().into(),
            (_, Some(image)) => format!("Ready · {:.1} GB", image.size_mb as f64 / 1000.).into(),
            (_, None) => "A Linux desktop with a browser. About 2 GB, downloaded once.".into(),
        };
        let controls = if building {
            vec![
                secondary_button("desktops-cancel", "Cancel", false, false)
                    .debug_selector(|| "settings-desktops-cancel".into())
                    .on_click(cx.listener(|_, _, _, cx| {
                        desktop_view::get(cx).read(cx).cancel_download();
                    }))
                    .into_any_element(),
            ]
        } else if overview.image.is_some() {
            vec![
                secondary_button("desktops-old-images", "Remove old versions", false, !ready)
                    .debug_selector(|| "settings-desktops-old-images".into())
                    .on_click(cx.listener(|_, _, _, cx| {
                        desktop_view::get(cx).update(cx, |d, cx| d.remove_old_images(cx));
                    }))
                    .into_any_element(),
            ]
        } else {
            vec![
                primary_button("desktops-download", "Download", !ready)
                    .debug_selector(|| "settings-desktops-download".into())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        if ready {
                            desktop_view::get(cx).update(cx, |d, cx| d.download(cx));
                        }
                    }))
                    .into_any_element(),
            ]
        };
        rows.push(self.row(
            Some("desktop-image"),
            false,
            "Desktop image",
            Some(image_line),
            controls,
        ));
        if let Some(error) = overview.error.as_deref().or(view.error("old-images")) {
            rows.push(note(error.to_owned()));
        }
        self.group(None, false, "Engine", None, None, rows)
    }

    fn desktops_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let desktops = desktop_view::get(cx);
        let list = desktops.read(cx).overview.desktops.clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, desktop) in list.iter().enumerate() {
            rows.push(self.desktop_row(index, desktop, cx));
        }
        if rows.is_empty() {
            rows.push(
                empty(
                    "desktop",
                    "No desktops yet",
                    Some("A Bot gets one the first time a task needs it.".into()),
                    None,
                )
                .into_any_element(),
            );
        }
        self.group(Some("desktop-list"), false, "Desktops", None, None, rows)
    }

    fn desktop_row(
        &self,
        index: usize,
        desktop: &DesktopView,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let desktops = desktop_view::get(cx);
        let view = desktops.read(cx);
        let busy = view.busy(&desktop.name);
        let error = view.error(&desktop.name).map(str::to_owned);
        let owner = self
            .ctx
            .bots
            .iter()
            .find(|bot| bot.id == desktop.bot)
            .map(|bot| bot.name.clone());
        let title = if desktop.shared {
            "Shared desktop".to_owned()
        } else {
            owner.map_or_else(
                || "Desktop of a deleted Bot".to_owned(),
                |label| format!("{label}'s desktop"),
            )
        };
        let mut detail = vec![desktop.name.clone()];
        if let Some(holder) = &desktop.queue.holder {
            detail.push(format!("{holder} is using it"));
        }
        match desktop.queue.waiting.len() {
            0 => {}
            1 => detail.push("1 Bot waiting".into()),
            count => detail.push(format!("{count} Bots waiting")),
        }
        if desktop.outdated {
            detail.push("updates on its next start".into());
        }
        if !desktop.detail.is_empty() {
            detail.push(desktop.detail.clone());
        }
        if let Some(error) = error {
            detail.push(error);
        }
        let confirming = self.desktops.confirm.as_deref() == Some(&desktop.name);
        let disabled = busy.is_some();
        let up = desktop.state.is_up();
        let name = desktop.name.clone();
        let mut controls = vec![status_badge(
            busy.unwrap_or(desktop.state.label()),
            if busy.is_some() {
                status_warn()
            } else {
                container_tone(desktop.state)
            },
            false,
        )];
        if up {
            let blocked = disabled || !desktop.can_view;
            controls.push(
                secondary_button(("desktop-open", index), "Open", false, blocked)
                    .when(!blocked, |d| {
                        d.on_click(cx.listener({
                            let name = name.clone();
                            move |_, _, _, cx| desktop_view::open(name.clone(), cx)
                        }))
                    })
                    .into_any_element(),
            );
            controls.push(
                secondary_button(("desktop-stop", index), "Stop", false, disabled)
                    .when(!disabled, |d| {
                        d.on_click(cx.listener({
                            let name = name.clone();
                            move |_, _, _, cx| {
                                desktop_view::get(cx).update(cx, |d, cx| d.stop(name.clone(), cx));
                            }
                        }))
                    })
                    .into_any_element(),
            );
        } else {
            let target = if desktop.shared {
                DesktopTarget::Shared
            } else {
                DesktopTarget::Private
            };
            controls.push(
                secondary_button(("desktop-start", index), "Start", false, disabled)
                    .when(!disabled, |d| {
                        d.on_click(cx.listener({
                            let bot = desktop.bot.clone();
                            move |_, _, _, cx| {
                                desktop_view::get(cx)
                                    .update(cx, |d, cx| d.start(target, bot.clone(), cx));
                            }
                        }))
                    })
                    .into_any_element(),
            );
            let removed = name.clone();
            controls.push(self.more_menu(
                format!("settings-desktop-more-{index}"),
                format!("More for {title}"),
                disabled,
                vec![
                    MenuChoice::new(
                        format!("settings-desktop-remove-{index}"),
                        "Delete desktop",
                        "trash",
                        move |this, _, _| this.desktops.confirm = Some(removed.clone()),
                    )
                    .danger(),
                ],
                cx,
            ));
        }
        let row = self.row(
            None,
            index == 0,
            title,
            Some(detail.join(" · ").into()),
            controls,
        );
        div()
            .child(row)
            .when(confirming, |d| {
                d.child(confirm(
                    "Delete this desktop, with its browser profile and sign-ins? The Bot's work folder is kept.",
                    vec![
                        secondary_button(("desktop-keep", index), "Cancel", false, false)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.desktops.confirm = None;
                                cx.notify();
                            }))
                            .into_any_element(),
                        secondary_button(("desktop-remove", index), "Delete", true, disabled)
                            .debug_selector(move || {
                                format!("settings-desktop-remove-confirm-{index}")
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.desktops.confirm = None;
                                desktop_view::get(cx)
                                    .update(cx, |d, cx| d.remove(name.clone(), cx));
                                cx.notify();
                            }))
                            .into_any_element(),
                    ],
                ))
            })
            .into_any_element()
    }

    fn desktops_limits(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.prefs.clone();
        let rows = vec![
            self.row(
                Some("bot-desktop-memory"),
                true,
                "Memory",
                None,
                vec![self.select(
                    "bot-desktop-memory",
                    "Memory for each desktop",
                    &p.bot_desktop_memory_mb.to_string(),
                    choices(
                        &[
                            (2048, "2 GB"),
                            (3072, "3 GB"),
                            (4096, "4 GB"),
                            (6144, "6 GB"),
                            (8192, "8 GB"),
                        ],
                        p.bot_desktop_memory_mb,
                        "MB",
                    ),
                    None,
                    cx,
                    |this, value, cx| {
                        if let Ok(value) = value.parse() {
                            this.update(cx, |p| p.bot_desktop_memory_mb = value);
                        }
                    },
                )],
            ),
            self.row(
                Some("bot-desktop-cpus"),
                false,
                "Processors",
                None,
                vec![self.select(
                    "bot-desktop-cpus",
                    "Processors for each desktop",
                    &p.bot_desktop_cpus.to_string(),
                    choices(
                        &[(1, "1"), (2, "2"), (4, "4"), (6, "6"), (8, "8")],
                        p.bot_desktop_cpus,
                        "",
                    ),
                    None,
                    cx,
                    |this, value, cx| {
                        if let Ok(value) = value.parse() {
                            this.update(cx, |p| p.bot_desktop_cpus = value);
                        }
                    },
                )],
            ),
            self.row(
                Some("bot-desktop-idle"),
                false,
                "Stop when unused",
                None,
                vec![self.select(
                    "bot-desktop-idle",
                    "Stop when unused",
                    &p.bot_desktop_idle_minutes.to_string(),
                    choices(
                        &[
                            (5, "After 5 minutes"),
                            (15, "After 15 minutes"),
                            (30, "After 30 minutes"),
                            (60, "After an hour"),
                            (0, "When the app closes"),
                        ],
                        p.bot_desktop_idle_minutes,
                        "minutes",
                    ),
                    None,
                    cx,
                    |this, value, cx| {
                        if let Ok(value) = value.parse() {
                            this.update(cx, |p| p.bot_desktop_idle_minutes = value);
                        }
                    },
                )],
            ),
            self.row(
                Some("bot-desktop-private"),
                false,
                titled(
                    "Private desktops at once",
                    "Beyond this, Bots on Automatic use the shared desktop.",
                ),
                None,
                vec![self.select(
                    "bot-desktop-private",
                    "Private desktops at once",
                    &p.bot_desktop_max_private.to_string(),
                    choices(
                        &[(1, "1"), (2, "2"), (3, "3"), (5, "5"), (8, "8")],
                        p.bot_desktop_max_private,
                        "",
                    ),
                    None,
                    cx,
                    |this, value, cx| {
                        if let Ok(value) = value.parse() {
                            this.update(cx, |p| p.bot_desktop_max_private = value);
                        }
                    },
                )],
            ),
        ];
        self.group(
            None,
            false,
            titled(
                "Limits per desktop",
                "They apply the next time a desktop starts.",
            ),
            None,
            None,
            rows,
        )
    }

    /// What Bots did on their desktops and on this PC.
    fn desktops_activity(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let entries = if self.disclosure_open("desktops-activity") {
            desktops::global()
                .map(|service| service.audit.recent(12))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let now = native_code_core::time::now_ms();
        let rows = if entries.is_empty() {
            vec![note(
                "Nothing yet. Bot actions appear here, without the text they typed.",
            )]
        } else {
            entries
                .into_iter()
                .map(|entry| {
                    let who = self
                        .ctx
                        .bots
                        .iter()
                        .find(|bot| bot.id == entry.bot)
                        .map(|bot| bot.name.clone())
                        .unwrap_or_else(|| "A Bot".into());
                    let place = match entry.target.as_str() {
                        "host" => "this PC",
                        "shared" => "the shared desktop",
                        _ => "its desktop",
                    };
                    let action = entry
                        .tool
                        .trim_start_matches("computer_")
                        .trim_start_matches("desktop_")
                        .replace('_', " ");
                    let mut line = format!("{who} · {action} on {place}");
                    if !entry.detail.is_empty() {
                        line.push_str(&format!(" · {}", entry.detail));
                    }
                    if entry.unattended {
                        line.push_str(" · unattended");
                    }
                    div()
                        .px_4()
                        .py(px(7.))
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(content(if entry.ok { 0.7 } else { 0.45 }))
                                .child(line),
                        )
                        .when(!entry.ok, |d| {
                            d.child(div().text_color(status_warn()).child("failed"))
                        })
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(content(0.35))
                                .child(crate::status::relative_time(entry.at_ms, now)),
                        )
                        .into_any_element()
                })
                .collect()
        };
        self.disclosure("desktops-activity", "Recent activity", None, rows, cx)
    }
}
