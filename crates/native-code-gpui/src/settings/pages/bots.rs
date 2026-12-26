use crate::settings::SettingsView;
use crate::{
    settings::{
        SettingsEvent,
        management::Target,
        widgets::{icon_action, secondary_button},
    },
    theme::*,
};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
impl SettingsView {
    pub(super) fn bots_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let rows = vec![self.row(
            Some("bots-enabled"),
            true,
            "Show bots",
            Some("Bots beside your tabs.".into()),
            vec![self.toggle(
                "bots-enabled",
                "Show bots",
                p.bots,
                false,
                cx,
                |this, on, cx| this.update(cx, |p| p.bots = on),
            )],
        )];
        let mut advanced = vec![self.row(
            Some("rail-bots-pinned"),
            true,
            "Pin bots to the icon rail",
            Some("Show Bots at the top of the collapsed project rail.".into()),
            vec![self.toggle(
                "rail-bots-pinned",
                "Pin bots to the icon rail",
                p.rail_bots_pinned,
                !p.bots,
                cx,
                |this, on, cx| this.update(cx, |p| p.rail_bots_pinned = on),
            )],
        )];
        if cfg!(target_os = "macos") {
            advanced.push(self.row(
                Some("bot-menu-bar-icon"),
                false,
                "Menu bar icon",
                Some("Quick access from the macOS menu bar.".into()),
                vec![self.toggle(
                    "bot-menu-bar-icon",
                    "Menu bar icon",
                    p.bot_menu_bar_icon,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.bot_menu_bar_icon = on),
                )],
            ));
        }
        let mut active = Vec::new();
        let mut archived = Vec::new();
        for (ix, bot) in self.ctx.bots.clone().into_iter().enumerate() {
            let show_id = bot.id.clone();
            let show = bot.show;
            let folders = bot.folders;
            let archive_id = bot.id.clone();
            let restore_id = bot.id.clone();
            let description = match bot.projects.split_last() {
                None => "No projects yet".to_owned(),
                Some((last, [])) => format!("Works on {last}"),
                Some((last, others)) => {
                    format!("Works on {} and {last}", others.join(", "))
                }
            };
            let description = if bot.archived {
                format!(
                    "Archived · {} · heartbeat {}",
                    description,
                    if bot.heartbeat_minutes == 0 {
                        "off".into()
                    } else {
                        format!("{}m", bot.heartbeat_minutes)
                    }
                )
            } else {
                format!(
                    "{description} · up to {} sub-agents",
                    bot.max_active_sessions
                )
            };
            let label = div()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .debug_selector(|| "settings-bot-mascot".into())
                        .size(px(16.))
                        .flex_shrink_0()
                        .child(crate::bots::avatar::avatar(
                            &bot.mascot,
                            bot.color,
                            "idle",
                            16.,
                            true,
                        )),
                )
                .child(
                    div()
                        .debug_selector(|| "settings-bot-name".into())
                        .min_w_0()
                        .truncate()
                        .child(bot.name.clone()),
                );
            let reset = bot.clone();
            let reset_control = icon_action(
                "reset-bot",
                format!("Reset {} to defaults", bot.name),
                "rotate-ccw",
                28.,
                14.,
                0.4,
                false,
            )
            .debug_selector(|| "settings-bot-reset".into())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_management(Target::ResetBot(reset.clone()), window, cx)
            }))
            .into_any_element();
            if bot.archived {
                let controls = vec![
                    icon_action(
                        "restore-bot",
                        format!("Restore {} to the rail", bot.name),
                        "rotate-ccw",
                        28.,
                        14.,
                        0.55,
                        false,
                    )
                    .debug_selector(|| "settings-bot-restore".into())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::BotArchive(restore_id.clone(), false))
                    }))
                    .into_any_element(),
                    reset_control,
                ];
                archived.push(
                    div()
                        .id(SharedString::from(format!(
                            "settings-archived-bot-{}",
                            bot.id
                        )))
                        .child(self.row(None, false, label, Some(description.into()), controls))
                        .into_any_element(),
                );
            } else {
                let controls = vec![
                    div()
                        .text_size(px(11.5))
                        .line_height(px(20.))
                        .text_color(content(0.45))
                        .child("Show spawned sessions")
                        .into_any_element(),
                    div()
                        .debug_selector(|| "settings-bot-sidebar-switch".into())
                        .flex_shrink_0()
                        .child(self.toggle(
                            "bot-sidebar-show",
                            format!("Show sessions started by {} in sidebar", bot.name),
                            show,
                            false,
                            cx,
                            move |_, on, cx| {
                                cx.emit(SettingsEvent::BotSidebar(show_id.clone(), on, folders))
                            },
                        ))
                        .into_any_element(),
                    icon_action(
                        "archive-bot",
                        format!("Archive {}", bot.name),
                        "archive",
                        28.,
                        14.,
                        0.4,
                        false,
                    )
                    .debug_selector(|| "settings-bot-archive".into())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::BotArchive(archive_id.clone(), true))
                    }))
                    .into_any_element(),
                    {
                        let export_id = bot.id.clone();
                        icon_action(
                            "export-bot-template",
                            format!("Export {} as a template", bot.name),
                            "share",
                            28.,
                            14.,
                            0.4,
                            false,
                        )
                        .debug_selector(|| "settings-bot-export".into())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::ExportBotTemplate(export_id.clone()))
                        }))
                        .into_any_element()
                    },
                    reset_control,
                ];
                active.push(
                    div()
                        .id(SharedString::from(format!("settings-bot-{}", bot.id)))
                        .child(self.row(None, ix == 0, label, Some(description.into()), controls))
                        .into_any_element(),
                );
            }
        }
        if active.is_empty() {
            active.push(super::super::widgets::note("No bots yet."));
        }
        let template_controls = vec![
            secondary_button("import-bot-template", "Import template…", false, false)
                .debug_selector(|| "settings-import-template".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ImportBotTemplate)))
                .into_any_element(),
            secondary_button("export-team-template", "Export team…", false, false)
                .debug_selector(|| "settings-export-team".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ExportTeamTemplate)))
                .into_any_element(),
        ];
        let templates = vec![
            self.row(
                Some("bot-templates"),
                true,
                "Portable Bot templates",
                Some(
                    "Export one Bot or your team as a versioned JSON + Markdown bundle. Import shows a detailed preview; existing Bots are only replaced after explicit confirmation."
                        .into(),
                ),
                template_controls,
            ),
        ];
        let mut groups = vec![
            self.group(None, true, "Bots", None, None, rows),
            self.group(
                Some("bot-templates"),
                false,
                "Templates",
                None,
                None,
                templates,
            ),
            self.group(Some("bot-list"), false, "Your bots", None, None, active),
        ];
        if !archived.is_empty() {
            advanced.push(
                div()
                    .p_3()
                    .child(self.group(
                        Some("bot-archived-list"),
                        true,
                        "Archived bots",
                        None,
                        None,
                        archived,
                    ))
                    .into_any_element(),
            );
        } else {
            advanced.push(self.row(
                Some("bot-archived-empty"),
                false,
                "Archived bots",
                Some("Archive a Bot to rest it here.".into()),
                vec![],
            ));
        }
        groups.push(self.disclosure("bots-advanced", "Advanced", None, advanced, cx));
        groups
    }
}
