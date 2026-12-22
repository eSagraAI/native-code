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
    pub(super) fn monos_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let rows = vec![self.row(
            Some("monos-enabled"),
            true,
            "Show bots",
            Some("Bots beside your tabs.".into()),
            vec![self.toggle(
                "monos-enabled",
                "Show bots",
                p.monos,
                false,
                cx,
                |this, on, cx| this.update(cx, |p| p.monos = on),
            )],
        )];
        let mut advanced = vec![self.row(
            Some("rail-monos-pinned"),
            true,
            "Pin bots to the icon rail",
            Some("Show Bots at the top of the collapsed project rail.".into()),
            vec![self.toggle(
                "rail-monos-pinned",
                "Pin bots to the icon rail",
                p.rail_monos_pinned,
                !p.monos,
                cx,
                |this, on, cx| this.update(cx, |p| p.rail_monos_pinned = on),
            )],
        )];
        if cfg!(target_os = "macos") {
            advanced.push(self.row(
                Some("mono-menu-bar-icon"),
                false,
                "Menu bar icon",
                Some("Quick access from the macOS menu bar.".into()),
                vec![self.toggle(
                    "mono-menu-bar-icon",
                    "Menu bar icon",
                    p.mono_menu_bar_icon,
                    false,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.mono_menu_bar_icon = on),
                )],
            ));
        }
        let mut active = Vec::new();
        let mut archived = Vec::new();
        for (ix, mono) in self.ctx.monos.clone().into_iter().enumerate() {
            let show_id = mono.id.clone();
            let show = mono.show;
            let folders = mono.folders;
            let archive_id = mono.id.clone();
            let restore_id = mono.id.clone();
            let description = match mono.projects.split_last() {
                None => "No projects yet".to_owned(),
                Some((last, [])) => format!("Works on {last}"),
                Some((last, others)) => {
                    format!("Works on {} and {last}", others.join(", "))
                }
            };
            let description = if mono.archived {
                format!(
                    "Archived · {} · heartbeat {}",
                    description,
                    if mono.heartbeat_minutes == 0 {
                        "off".into()
                    } else {
                        format!("{}m", mono.heartbeat_minutes)
                    }
                )
            } else {
                format!(
                    "{description} · up to {} sub-agents",
                    mono.max_active_sessions
                )
            };
            let label = div()
                .min_w_0()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .debug_selector(|| "settings-mono-mascot".into())
                        .size(px(16.))
                        .flex_shrink_0()
                        .child(crate::monos::avatar::avatar(
                            &mono.mascot,
                            mono.color,
                            "idle",
                            16.,
                            true,
                        )),
                )
                .child(
                    div()
                        .debug_selector(|| "settings-mono-name".into())
                        .min_w_0()
                        .truncate()
                        .child(mono.name.clone()),
                );
            let reset = mono.clone();
            let reset_control = icon_action(
                "reset-mono",
                format!("Reset {} to defaults", mono.name),
                "rotate-ccw",
                28.,
                14.,
                0.4,
                false,
            )
            .debug_selector(|| "settings-mono-reset".into())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_management(Target::ResetMono(reset.clone()), window, cx)
            }))
            .into_any_element();
            if mono.archived {
                let controls = vec![
                    icon_action(
                        "restore-mono",
                        format!("Restore {} to the rail", mono.name),
                        "rotate-ccw",
                        28.,
                        14.,
                        0.55,
                        false,
                    )
                    .debug_selector(|| "settings-mono-restore".into())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::MonoArchive(restore_id.clone(), false))
                    }))
                    .into_any_element(),
                    reset_control,
                ];
                archived.push(
                    div()
                        .id(SharedString::from(format!(
                            "settings-archived-mono-{}",
                            mono.id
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
                        .debug_selector(|| "settings-mono-sidebar-switch".into())
                        .flex_shrink_0()
                        .child(self.toggle(
                            "mono-sidebar-show",
                            format!("Show sessions started by {} in sidebar", mono.name),
                            show,
                            false,
                            cx,
                            move |_, on, cx| {
                                cx.emit(SettingsEvent::MonoSidebar(show_id.clone(), on, folders))
                            },
                        ))
                        .into_any_element(),
                    icon_action(
                        "archive-mono",
                        format!("Archive {}", mono.name),
                        "archive",
                        28.,
                        14.,
                        0.4,
                        false,
                    )
                    .debug_selector(|| "settings-mono-archive".into())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::MonoArchive(archive_id.clone(), true))
                    }))
                    .into_any_element(),
                    {
                        let export_id = mono.id.clone();
                        icon_action(
                            "export-mono-template",
                            format!("Export {} as a template", mono.name),
                            "share",
                            28.,
                            14.,
                            0.4,
                            false,
                        )
                        .debug_selector(|| "settings-mono-export".into())
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(SettingsEvent::ExportMonoTemplate(export_id.clone()))
                        }))
                        .into_any_element()
                    },
                    reset_control,
                ];
                active.push(
                    div()
                        .id(SharedString::from(format!("settings-mono-{}", mono.id)))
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
                .child("Import template…")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ImportMonoTemplate)))
                .into_any_element(),
            secondary_button("export-team-template", "Export team…", false, false)
                .debug_selector(|| "settings-export-team".into())
                .child("Export team…")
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
                Some("mono-templates"),
                false,
                "Templates",
                None,
                None,
                templates,
            ),
            self.group(Some("mono-list"), false, "Your bots", None, None, active),
        ];
        if !archived.is_empty() {
            advanced.push(
                div()
                    .p_3()
                    .child(self.group(
                        Some("mono-archived-list"),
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
                Some("mono-archived-empty"),
                false,
                "Archived bots",
                Some("Archive a Bot to rest it here.".into()),
                vec![],
            ));
        }
        groups.push(self.disclosure("monos-advanced", "Advanced", None, advanced, cx));
        groups
    }
}
