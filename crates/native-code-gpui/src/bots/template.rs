//! Portable Bot/team template UI: save JSON + Markdown through native dialogs,
//! and preview/import a template with explicit conflict handling.
use super::*;
use gpui::PromptLevel;
use native_code_core::bot::template::{
    self as bot_template, BotImportAction, BotTemplate, ImportOptions, ImportOutcome, ImportPreview,
};

pub(super) struct TemplateImport {
    pub(super) template: BotTemplate,
    pub(super) preview: ImportPreview,
    pub(super) source: String,
    pub(super) overwrite: bool,
    pub(super) import_skills: bool,
    pub(super) busy: bool,
    pub(super) error: Option<String>,
}

fn template_message(
    cx: &mut Context<Bots>,
    level: PromptLevel,
    title: &'static str,
    detail: Option<String>,
) {
    cx.spawn(async move |this, cx| {
        let _ = this.update_in(cx, |_this, window, cx| {
            let prompt = window.prompt(level, title, detail.as_deref(), &["OK"], cx);
            cx.spawn(async move |_, _| {
                let _ = prompt.await;
            })
            .detach();
        });
    })
    .detach();
}

fn native_switch(
    id: &'static str,
    label: String,
    on: bool,
    disabled: bool,
    cx: &mut Context<Bots>,
    change: impl Fn(&mut Bots, bool, &mut Context<Bots>) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .debug_selector(move || format!("template-switch-{id}"))
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .relative()
        .h(px(20.))
        .w(px(36.))
        .flex_shrink_0()
        .rounded_full()
        .bg(if on { accent_color() } else { content(0.2) })
        .when(disabled, |d| d.opacity(0.4))
        .when(!disabled, |d| {
            d.tab_index(0)
                .focus(crate::primitives::focus_ring)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| change(this, !on, cx)))
        })
        .child(
            div()
                .absolute()
                .top(px(2.))
                .left(px(if on { 18. } else { 2. }))
                .size(px(16.))
                .rounded_full()
                .bg(gpui::white()),
        )
        .into_any_element()
}

fn action_tint(action: &BotImportAction) -> gpui::Hsla {
    match action {
        BotImportAction::Create => status_ok(),
        BotImportAction::Rename { .. } => status_warn(),
        BotImportAction::Replace { .. } => status_fail(),
    }
}

impl Bots {
    /// Export the given Bot (or the whole non-archived roster as a team) to
    /// JSON plus a Markdown companion using the native save dialog.
    pub(crate) fn export_template_dialog(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let ids: Vec<String> = match &id {
            Some(id) => vec![id.clone()],
            None => self
                .roster
                .bots
                .iter()
                .filter(|bot| !bot.archived)
                .map(|bot| bot.id.clone())
                .collect(),
        };
        self.export_template_ids(ids, cx);
    }

    pub(crate) fn export_template_ids(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let single = if ids.len() == 1 {
            Some(ids[0].clone())
        } else {
            None
        };
        if ids.is_empty() {
            template_message(
                cx,
                PromptLevel::Info,
                "Nothing to export",
                Some("Create a Bot first; archived Bots are not part of a team export.".into()),
            );
            return;
        }
        let options = bot_template::ExportOptions::default();
        let exported = match &single {
            Some(id) => bot_template::export_bot(&self.root, &self.roster, id, &options),
            None => bot_template::export_template(&self.root, &self.roster, &ids, &options),
        };
        let template = match exported {
            Ok(template) => template,
            Err(error) => {
                template_message(
                    cx,
                    PromptLevel::Critical,
                    "Cannot export template",
                    Some(error),
                );
                return;
            }
        };
        let json = match template.to_json() {
            Ok(json) => json,
            Err(error) => {
                template_message(
                    cx,
                    PromptLevel::Critical,
                    "Cannot export template",
                    Some(error.to_string()),
                );
                return;
            }
        };
        let markdown = match template.to_markdown() {
            Ok(markdown) => markdown,
            Err(error) => {
                template_message(
                    cx,
                    PromptLevel::Critical,
                    "Cannot export template",
                    Some(error.to_string()),
                );
                return;
            }
        };
        let filename = bot_template::suggested_filename(&template);
        let directory = crate::runtime::read_store(&self.store)
            .lock()
            .ok()
            .and_then(|db| db.data_dir().map(std::path::Path::to_path_buf))
            .filter(|dir| dir.exists())
            .unwrap_or_else(crate::data_dir);
        let prompt = cx.prompt_for_new_path(&directory, Some(&filename));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = prompt.await else {
                return;
            };
            let work = cx.background_executor().spawn(async move {
                let mut markdown_path = path.clone();
                markdown_path.set_extension("md");
                std::fs::write(&path, json)
                    .map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
                std::fs::write(&markdown_path, markdown).map_err(|error| {
                    format!("Cannot write {}: {error}", markdown_path.display())
                })?;
                Ok::<_, String>((path, markdown_path))
            });
            let result = work.await;
            let _ = this.update_in(cx, |_this, window, cx| match result {
                Ok((json_path, markdown_path)) => {
                    let detail = format!(
                        "Saved {}\nand Markdown overview {}",
                        json_path.display(),
                        markdown_path.display()
                    );
                    let prompt = window.prompt(
                        PromptLevel::Info,
                        "Template exported",
                        Some(&detail),
                        &["OK"],
                        cx,
                    );
                    cx.spawn(async move |_, _| {
                        let _ = prompt.await;
                    })
                    .detach();
                }
                Err(error) => {
                    let prompt = window.prompt(
                        PromptLevel::Critical,
                        "Cannot export template",
                        Some(&error),
                        &["OK"],
                        cx,
                    );
                    cx.spawn(async move |_, _| {
                        let _ = prompt.await;
                    })
                    .detach();
                }
            });
        })
        .detach();
    }

    /// Pick a template file, validate it and show the detailed preview before
    /// anything is written or any Bot is created.
    pub(crate) fn choose_template_import(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a Bot template JSON".into()),
        });
        let root = self.root.clone();
        let roster = self.roster.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let work = cx.background_executor().spawn(async move {
                let metadata = std::fs::metadata(&path)
                    .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
                if metadata.len() > bot_template::MAX_TEMPLATE_BYTES as u64 {
                    return Err(format!(
                        "Template exceeds the {} KB limit",
                        bot_template::MAX_TEMPLATE_BYTES / 1024
                    ));
                }
                let text = std::fs::read_to_string(&path)
                    .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
                let template = bot_template::parse(&text).map_err(|error| error.to_string())?;
                let preview = bot_template::preview_import(
                    &roster,
                    &template,
                    &ImportOptions::default(),
                    &root,
                )?;
                Ok::<_, String>((template, preview, path.display().to_string()))
            });
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((template, preview, source)) => {
                    this.template_import = Some(TemplateImport {
                        template,
                        preview,
                        source,
                        overwrite: false,
                        import_skills: true,
                        busy: false,
                        error: None,
                    });
                    cx.notify();
                }
                Err(error) => {
                    let prompt = window.prompt(
                        PromptLevel::Critical,
                        "Cannot import Bot template",
                        Some(&error),
                        &["OK"],
                        cx,
                    );
                    cx.spawn(async move |_, _| {
                        let _ = prompt.await;
                    })
                    .detach();
                }
            });
        })
        .detach();
    }

    fn recompute_template_import(&mut self) {
        let Some(state) = self.template_import.as_ref() else {
            return;
        };
        let options = ImportOptions {
            overwrite: state.overwrite,
            import_skills: state.import_skills,
        };
        let template = state.template.clone();
        let roster = self.roster.clone();
        let root = self.root.clone();
        let result = bot_template::preview_import(&roster, &template, &options, &root);
        if let Some(state) = self.template_import.as_mut() {
            match result {
                Ok(preview) => {
                    state.preview = preview;
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
        }
    }

    fn apply_template_import(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.template_import.as_ref() else {
            return;
        };
        if state.busy {
            return;
        }
        let template = state.template.clone();
        let options = ImportOptions {
            overwrite: state.overwrite,
            import_skills: state.import_skills,
        };
        if let Some(state) = self.template_import.as_mut() {
            state.busy = true;
            state.error = None;
        }
        let root = self.root.clone();
        let mut roster = self.roster.clone();
        let work = cx.background_executor().spawn(async move {
            let outcome = bot_template::apply_import(&root, &mut roster, &template, &options)?;
            Ok::<_, String>((roster, outcome))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((roster, outcome)) => {
                    this.roster = roster;
                    this.template_import = None;
                    this.save(cx);
                    this.refresh_skill_library();
                    if let Some(active) = this.active.clone() {
                        this.reload_files(&active, cx);
                        this.configure_chat(&active, cx);
                    }
                    this.changed(cx);
                    let detail = import_summary(&outcome);
                    let prompt = window.prompt(
                        PromptLevel::Info,
                        "Bot template imported",
                        Some(&detail),
                        &["OK"],
                        cx,
                    );
                    cx.spawn(async move |_, _| {
                        let _ = prompt.await;
                    })
                    .detach();
                }
                Err(error) => {
                    if let Some(state) = this.template_import.as_mut() {
                        state.busy = false;
                        state.error = Some(error);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn template_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.template_import.as_ref()?;
        let preview = &state.preview;
        let busy = state.busy;
        let overwrite = state.overwrite;
        let import_skills = state.import_skills;
        let size = window.viewport_size();
        let width = 620f32.min(size.width.as_f32() - 24.);
        let height = 580f32.min(size.height.as_f32() - 32.);
        let mut bots = Vec::new();
        for bot in &preview.bots {
            let tint = action_tint(&bot.action);
            let action_label = bot.action.label();
            let color = format!("#{:06x}", bot.color);
            bots.push(
                div()
                    .id(SharedString::from(format!("template-bot-{}", bot.index)))
                    .debug_selector({
                        let index = bot.index;
                        move || format!("template-import-bot-{index}")
                    })
                    .flex()
                    .items_start()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .when(bot.index + 1 < preview.bots.len(), |d| {
                        d.border_b_1().border_color(content(0.05))
                    })
                    .child(
                        div()
                            .mt(px(3.))
                            .size(px(10.))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(gpui::rgb(bot.color)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child(if bot.final_name == bot.template_name {
                                                bot.final_name.clone()
                                            } else {
                                                format!("{} → {}", bot.template_name, bot.final_name)
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .border_1()
                                            .border_color(tint.opacity(0.35))
                                            .px(px(6.))
                                            .py(px(1.))
                                            .text_size(px(9.5))
                                            .text_color(tint)
                                            .child(action_label),
                                    ),
                            )
                            .when(!bot.role.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(content(0.55))
                                        .child(bot.role.clone()),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(content(0.4))
                                    .child(format!(
                                        "{} · color {color} · SOUL {} B · {} seed{} · {} habit{} (paused) · {} skill{}",
                                        bot.mascot,
                                        bot.soul_bytes,
                                        bot.seed_count,
                                        if bot.seed_count == 1 { "" } else { "s" },
                                        bot.habit_count,
                                        if bot.habit_count == 1 { "" } else { "s" },
                                        bot.skill_count,
                                        if bot.skill_count == 1 { "" } else { "s" },
                                    )),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if bots.is_empty() {
            bots.push(
                div()
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child("No Bots in this template")
                    .into_any_element(),
            );
        }
        let has_embedded = preview.skills.iter().any(|skill| skill.embedded);
        let skill_rows: Vec<AnyElement> = preview
            .skills
            .iter()
            .map(|skill| {
                let text = match &skill.action {
                    native_code_core::skills::library::InstallAction::Install => {
                        "install into library".to_string()
                    }
                    native_code_core::skills::library::InstallAction::Update { from } => {
                        format!("update v{from} → v{}", skill.version)
                    }
                    native_code_core::skills::library::InstallAction::Unchanged => {
                        "already installed".to_string()
                    }
                };
                div()
                    .text_size(px(11.5))
                    .text_color(content(0.55))
                    .child(format!(
                        "{} v{} — {}{}",
                        skill.name,
                        skill.version,
                        text,
                        if skill.embedded { "" } else { " (reference)" }
                    ))
                    .into_any_element()
            })
            .collect();
        let replace_count = preview.replace_count;
        let total_bots = preview.bots.len();
        let action_label = if replace_count > 0 {
            format!("Replace {replace_count} & import")
        } else if total_bots == 1 {
            "Import Bot".to_string()
        } else {
            format!("Import {total_bots} Bots")
        };
        let error = state.error.clone();
        let notice = preview.description.clone();
        let source = state.source.clone();
        let name = preview.template_name.clone();
        let version = preview.version;
        let unresolved = preview.unresolved_skills.clone();
        let habits_paused = preview.habits_paused;
        let has_skills = !preview.skills.is_empty();
        let weak = cx.weak_entity();
        let mut body = div()
            .debug_selector(|| "template-import-dialog".into())
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .px_5()
            .pt_4()
            .pb_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(content(1.))
                                    .child(format!("Import template · {name}")),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(content(0.4))
                                    .child(format!("schema v{version} · {source}")),
                            ),
                    ),
            )
            .when(!notice.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(17.))
                        .text_color(content(0.6))
                        .child(notice),
                )
            })
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.42))
                    .child(format!(
                        "{} Bot{} · {} habit{} imported paused · no projects, chats, sessions, API keys or connector tokens travel in a template.",
                        total_bots,
                        if total_bots == 1 { "" } else { "s" },
                        habits_paused,
                        if habits_paused == 1 { "" } else { "s" },
                    )),
            )
            .child(
                div()
                    .id("template-import-scroll")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .mb_2()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(content(0.42))
                            .child("BOTS"),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .rounded_lg()
                            .border_1()
                            .border_color(content(0.08))
                            .bg(content(0.025))
                            .children(bots),
                    )
                    .when(has_skills, |d| {
                        d.child(
                            div()
                                .pt_3()
                                .pb_1()
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(content(0.42))
                                .child("SKILLS"),
                        )
                        .child(
                            div()
                                .rounded_lg()
                                .border_1()
                                .border_color(content(0.08))
                                .bg(content(0.025))
                                .px_3()
                                .py_2()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .children(skill_rows),
                        )
                    })
                    .when(!unresolved.is_empty(), |d| {
                        d.child(
                            div()
                                .pt_2()
                                .text_size(px(11.))
                                .text_color(status_warn())
                                .child(format!(
                                    "References not installed locally (kept as disabled names): {}",
                                    unresolved.join(", ")
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(if overwrite && replace_count > 0 {
                        status_fail().opacity(0.35)
                    } else {
                        content(0.08)
                    })
                    .bg(if overwrite && replace_count > 0 {
                        status_fail().opacity(0.06)
                    } else {
                        content(0.025)
                    })
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(content(0.85))
                                    .child("Replace existing Bots with the same name"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(if overwrite && replace_count > 0 {
                                        status_fail()
                                    } else {
                                        content(0.4)
                                    })
                                    .child(if overwrite && replace_count > 0 {
                                        format!(
                                            "Explicit confirmation: this overwrites identity, settings, SOUL, memory seeds and paused habits of {replace_count} existing Bot{}. Conversation history and projects stay.",
                                            if replace_count == 1 { "" } else { "s" }
                                        )
                                    } else {
                                        "Off by default: name conflicts are imported as renamed copies and existing Bots are never touched.".to_string()
                                    }),
                            ),
                    )
                    .child(native_switch(
                        "template-overwrite",
                        "Replace existing Bots with the same name".into(),
                        overwrite,
                        busy,
                        cx,
                        |this, on, cx| {
                            if let Some(state) = this.template_import.as_mut() {
                                state.overwrite = on;
                            }
                            this.recompute_template_import();
                            cx.notify();
                        },
                    )),
            )
            .when(has_embedded, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_3()
                        .py_1()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(content(0.65))
                                .child("Install embedded skill definitions into the local library (updates only when the version differs)"),
                        )
                        .child(native_switch(
                            "template-import-skills",
                            "Install embedded skills".into(),
                            import_skills,
                            busy,
                            cx,
                            |this, on, cx| {
                                if let Some(state) = this.template_import.as_mut() {
                                    state.import_skills = on;
                                }
                                this.recompute_template_import();
                                cx.notify();
                            },
                        )),
                )
            })
            .when_some(error, |d, error| {
                d.child(
                    div()
                        .id("template-import-error")
                        .debug_selector(|| "template-import-error".into())
                        .role(Role::Alert)
                        .rounded_md()
                        .border_1()
                        .border_color(status_fail().opacity(0.35))
                        .bg(status_fail().opacity(0.08))
                        .px_3()
                        .py_2()
                        .text_size(px(11.5))
                        .text_color(status_fail())
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(
                        crate::modal::disabled(
                            crate::modal::ghost_button("cancel-template-import", "Cancel"),
                            busy,
                        )
                        .debug_selector(|| "template-import-cancel".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.template_import = None;
                            cx.notify();
                        })),
                    )
                    .child({
                        let button = if replace_count > 0 {
                            crate::modal::danger_button("apply-template-import", action_label)
                        } else {
                            crate::modal::primary_button("apply-template-import", action_label)
                        };
                        crate::modal::disabled(button, busy)
                            .debug_selector(|| "template-import-apply".into())
                            .when(!busy, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.apply_template_import(cx)
                                }))
                            })
                    }),
            );
        if busy {
            body = body.child(
                div()
                    .text_size(px(11.))
                    .text_color(content(0.5))
                    .child("Importing…"),
            );
        }
        Some(
            div()
                .absolute()
                .size_full()
                .child(
                    gpui::deferred(
                        gpui::anchored()
                            .position(gpui::point(px(0.), px(0.)))
                            .child(
                                div()
                                    .w(size.width)
                                    .h(size.height)
                                    .bg(gpui::black().opacity(0.4))
                                    .occlude(),
                            ),
                    )
                    .with_priority(99),
                )
                .child(
                    popover(
                        "bot-template-import",
                        Anchor::Point(gpui::point(
                            px((size.width.as_f32() - width) / 2.),
                            px((size.height.as_f32() - height) / 2.),
                        )),
                    )
                    .ignore(self.notice_region.clone())
                    .modal_surface(true)
                    .without_animation()
                    .priority(100)
                    .width(width)
                    .height(height)
                    .gap(0.)
                    .on_dismiss(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if this
                                .template_import
                                .as_ref()
                                .is_some_and(|state| !state.busy)
                            {
                                this.template_import = None;
                            }
                            cx.notify();
                        });
                    })
                    .child(div().size_full().child(body)),
                )
                .into_any_element(),
        )
    }
}

fn import_summary(outcome: &ImportOutcome) -> String {
    let mut lines = Vec::new();
    for bot in &outcome.bots {
        let detail = if bot.replaced {
            "replaced"
        } else if bot.renamed_from.is_some() {
            "created (renamed to avoid a conflict)"
        } else {
            "created"
        };
        lines.push(format!("• {} — {detail}", bot.name));
    }
    if !outcome.skills.installed.is_empty() || !outcome.skills.updated.is_empty() {
        lines.push(format!("Skills: {}", outcome.skills.summary()));
    }
    if outcome.habits_paused > 0 {
        lines.push(format!(
            "{} habit{} imported paused/disabled.",
            outcome.habits_paused,
            if outcome.habits_paused == 1 { "" } else { "s" }
        ));
    }
    if !outcome.unresolved_skills.is_empty() {
        lines.push(format!(
            "Skill references not installed locally: {}",
            outcome.unresolved_skills.join(", ")
        ));
    }
    lines.join("\n")
}
