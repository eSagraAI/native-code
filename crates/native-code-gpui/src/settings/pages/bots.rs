use crate::settings::SettingsView;
use crate::{
    settings::{
        SettingsEvent,
        management::Target,
        widgets::{Choice, empty, secondary_button},
    },
    theme::*,
};
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
impl SettingsView {
    pub(super) fn bots_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let mut rows = vec![self.toggle_row(
            "bots-enabled",
            true,
            "Show Bots",
            None,
            p.bots,
            cx,
            |p, on| p.bots = on,
        )];
        let mut advanced = vec![self.row(
            Some("rail-bots-pinned"),
            true,
            "Pin Bots to the icon rail",
            None,
            vec![self.toggle(
                "rail-bots-pinned",
                "Pin Bots to the icon rail",
                p.rail_bots_pinned,
                !p.bots,
                cx,
                |this, on, cx| this.update(cx, |p| p.rail_bots_pinned = on),
            )],
        )];
        let mut active = Vec::new();
        let mut archived = Vec::new();
        for (ix, bot) in self.ctx.bots.clone().into_iter().enumerate() {
            let show_id = bot.id.clone();
            let show = bot.show;
            let folders = bot.folders;
            let archive_id = bot.id.clone();
            let restore_id = bot.id.clone();
            let export_id = bot.id.clone();
            let description = match bot.projects.split_last() {
                None => "No projects yet".to_owned(),
                Some((last, [])) => format!("Works on {last}"),
                Some((last, others)) => {
                    format!("Works on {} and {last}", others.join(", "))
                }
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
            let reset = Choice::new(
                "settings-bot-reset",
                "Reset to defaults…",
                "rotate-ccw",
                move |this, window, cx| {
                    this.open_management(Target::ResetBot(reset.clone()), window, cx)
                },
            )
            .danger();
            let menu = SharedString::from(format!("settings-bot-more-{}", bot.id));
            let more = format!("More for {}", bot.name);
            if bot.archived {
                let controls = vec![
                    secondary_button(
                        SharedString::from(format!("restore-bot-{}", bot.id)),
                        "Restore",
                        false,
                        false,
                    )
                    .aria_label(format!("Restore {} to the rail", bot.name))
                    .debug_selector(|| "settings-bot-restore".into())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::BotArchive(restore_id.clone(), false))
                    }))
                    .into_any_element(),
                    self.more_menu(menu, more, false, vec![reset], cx),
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
                        .child("Sessions in sidebar")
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
                    self.more_menu(
                        menu,
                        more,
                        false,
                        vec![
                            Choice::new(
                                "settings-bot-export",
                                "Export as template…",
                                "share",
                                move |_, _, cx| {
                                    cx.emit(SettingsEvent::ExportBotTemplate(export_id.clone()))
                                },
                            ),
                            Choice::new(
                                "settings-bot-archive",
                                "Archive",
                                "archive",
                                move |_, _, cx| {
                                    cx.emit(SettingsEvent::BotArchive(archive_id.clone(), true))
                                },
                            ),
                            reset,
                        ],
                        cx,
                    ),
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
            active.push(empty("bot", "No Bots yet", None, None).into_any_element());
        }
        let template_controls = vec![
            secondary_button("describe-bot", "Describe…", false, false)
                .debug_selector(|| "settings-describe-bot".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::DescribeBot)))
                .into_any_element(),
            secondary_button("team-packs", "Team packs…", false, false)
                .debug_selector(|| "settings-team-packs".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::TeamPacks)))
                .into_any_element(),
            secondary_button("import-bot-template", "Import…", false, false)
                .debug_selector(|| "settings-import-template".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ImportBotTemplate)))
                .into_any_element(),
            secondary_button("export-team-template", "Export team…", false, false)
                .debug_selector(|| "settings-export-team".into())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ExportTeamTemplate)))
                .into_any_element(),
        ];
        rows.push(self.row(
            Some("bot-templates"),
            false,
            "Templates",
            Some(
                "Draft a Bot from a description, start from a team pack, or share a Bot or team as a file."
                    .into(),
            ),
            template_controls,
        ));
        let mut groups = vec![
            self.lead(rows),
            self.group(Some("bot-list"), false, "Your Bots", None, None, active),
        ];
        advanced.push(self.row(
            Some("bot-archived-list"),
            false,
            "Archived Bots",
            archived.is_empty().then(|| "None.".into()),
            vec![],
        ));
        advanced.extend(archived);
        groups.push(self.disclosure("bots-advanced", "Advanced", None, advanced, cx));
        groups
    }
}
