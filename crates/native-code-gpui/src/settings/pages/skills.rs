use crate::{
    settings::{
        SettingsView,
        management::Target,
        widgets::{icon_action, note, page_header, secondary_button, status_badge},
    },
    theme::*,
};
use gpui::{
    AnyElement, ClipboardItem, Context, Focusable, Role, SharedString, Task, div, prelude::*, px,
};
use native_code_core::skills::library::{self, InstallAction, InstallReport, InstalledSkill};

#[derive(Default)]
pub(crate) struct SkillsLibraryState {
    pub loaded: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub items: Vec<InstalledSkill>,
    pub preview: Option<library::ImportPreview>,
    pub preview_loading: bool,
    pub preview_error: Option<String>,
    pub busy: Option<String>,
    pub notice: Option<(String, bool)>,
    pub confirm_uninstall: Option<String>,
    pub generation: u64,
    pub task: Option<Task<()>>,
}

/// The path discovery records and the preferences store, using the same
/// forward-slash normalization as core's `path_to_js`.
fn library_md_path(root: &std::path::Path, name: &str) -> (std::path::PathBuf, String) {
    let path = library::skill_md_path(root, name);
    let text = path.to_string_lossy();
    let display = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
    };
    // Discovery normalizes separators with `path_to_js`; use the same text so
    // preview lookup and the disabled-path preference match exactly.
    (std::path::PathBuf::from(display.clone()), display)
}

impl SettingsView {
    pub(crate) fn skill_library_root(&self) -> Option<std::path::PathBuf> {
        self.ctx
            .data_dir
            .as_ref()
            .map(|dir| library::root_for_data(dir))
    }

    /// Loads installed skill metadata on a worker. The previous list stays
    /// visible while refreshing so the page never flashes empty.
    pub(crate) fn refresh_library(&mut self, cx: &mut Context<Self>) {
        self.skill_library.generation += 1;
        let generation = self.skill_library.generation;
        self.skill_library.error = None;
        let Some(root) = self.skill_library_root() else {
            self.skill_library.loaded = true;
            self.skill_library.loading = false;
            self.skill_library.items.clear();
            cx.notify();
            return;
        };
        self.skill_library.loading = true;
        let work = cx
            .background_executor()
            .spawn(async move { library::list(&root) });
        self.skill_library.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skill_library.generation != generation {
                    return;
                }
                this.skill_library.loading = false;
                this.skill_library.loaded = true;
                match result {
                    Ok(items) => {
                        this.skill_library.items = items;
                        this.skill_library.error = None;
                    }
                    Err(error) => {
                        this.skill_library.error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn inspect_skill_source(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        self.skill_library.notice = None;
        self.skill_library.preview_error = None;
        self.skill_library.preview = None;
        self.skill_library.confirm_uninstall = None;
        let Some(root) = self.skill_library_root() else {
            self.skill_library.preview_error =
                Some("Installed skills are unavailable without an app data folder.".into());
            cx.notify();
            return;
        };
        self.skill_library.preview_loading = true;
        self.skill_library.generation += 1;
        let generation = self.skill_library.generation;
        let work = cx
            .background_executor()
            .spawn(async move { library::inspect_source(&root, &path) });
        self.skill_library.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skill_library.generation != generation {
                    return;
                }
                this.skill_library.preview_loading = false;
                match result {
                    Ok(preview) => {
                        this.skill_library.preview = Some(preview);
                        this.skill_library.preview_error = None;
                    }
                    Err(error) => {
                        this.skill_library.preview_error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose_skill_source(&mut self, directories: bool, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some(if directories {
                "Choose a skill folder or local catalog".into()
            } else {
                "Choose a SKILL.md or skill bundle JSON".into()
            }),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    this.inspect_skill_source(path, cx);
                });
            }
        })
        .detach();
    }

    fn dismiss_skill_preview(&mut self, cx: &mut Context<Self>) {
        self.skill_library.preview = None;
        self.skill_library.preview_error = None;
        self.skill_library.preview_loading = false;
        cx.notify();
    }

    fn apply_skill_preview(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.skill_library.preview.clone() else {
            return;
        };
        let definitions: Vec<_> = preview
            .candidates
            .iter()
            .filter(|candidate| !matches!(&candidate.action, InstallAction::Unchanged))
            .map(|candidate| candidate.definition.clone())
            .collect();
        if definitions.is_empty() {
            self.skill_library.notice = Some((
                "Already up to date; bump the skill version to update it.".into(),
                true,
            ));
            self.dismiss_skill_preview(cx);
            return;
        }
        let Some(root) = self.skill_library_root() else {
            return;
        };
        self.skill_library.busy = Some("Installing skills…".into());
        self.skill_library.notice = None;
        self.skill_library.preview_error = None;
        let work = cx.background_executor().spawn(async move {
            library::install(&root, &definitions, native_code_core::time::now_ms())
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.skill_library.busy = None;
                match result {
                    Ok(report) => {
                        this.skill_library.notice = Some((report_notice(&report), true));
                        this.skill_library.preview = None;
                        this.skill_library.preview_error = None;
                        this.refresh(cx);
                    }
                    Err(error) => {
                        this.skill_library.preview_error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn uninstall_library_skill(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(root) = self.skill_library_root() else {
            return;
        };
        self.skill_library.confirm_uninstall = None;
        self.skill_library.busy = Some(format!("Uninstalling {name}…"));
        self.skill_library.notice = None;
        let target = name.clone();
        let work = cx
            .background_executor()
            .spawn(async move { library::uninstall(&root, &target) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.skill_library.busy = None;
                match result {
                    Ok(()) => {
                        this.skill_library.notice = Some((format!("Uninstalled {name}"), true));
                        if this.skill_library.preview.as_ref().is_some_and(|preview| {
                            preview
                                .candidates
                                .iter()
                                .any(|candidate| candidate.definition.name == name)
                        }) {
                            this.skill_library.preview = None;
                        }
                        this.refresh(cx);
                    }
                    Err(error) => {
                        this.skill_library.notice = Some((error, false));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn library_preview_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(preview) = self.skill_library.preview.clone() else {
            return div().into_any_element();
        };
        let busy = self.skill_library.busy.is_some();
        let has_changes = preview
            .candidates
            .iter()
            .any(|candidate| !matches!(&candidate.action, InstallAction::Unchanged));
        let updates = preview
            .candidates
            .iter()
            .filter(|candidate| matches!(&candidate.action, InstallAction::Update { .. }))
            .count();
        let action_label = if updates > 0 {
            if updates == 1 {
                "Update skill"
            } else {
                "Update skills"
            }
        } else if preview.candidates.len() == 1 {
            "Install skill"
        } else {
            "Install skills"
        };
        let mut rows = Vec::new();
        for candidate in &preview.candidates {
            let def = &candidate.definition;
            let action_text = match &candidate.action {
                InstallAction::Install => "New install".to_string(),
                InstallAction::Update { from } => format!("Update v{from} → v{}", def.version),
                InstallAction::Unchanged => "Already up to date".to_string(),
            };
            let action_tint = match &candidate.action {
                InstallAction::Install => status_ok(),
                InstallAction::Update { .. } => accent_color(),
                InstallAction::Unchanged => content(0.5),
            };
            let meta = [
                def.author.clone().map(|a| format!("by {a}")),
                def.source.clone().map(|s| format!("source {s}")),
                (!def.tags.is_empty()).then(|| def.tags.join(", ")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            rows.push(
                div()
                    .debug_selector(|| "skill-import-candidate".into())
                    .mt_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.03))
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(format!("{} v{}", def.name, def.version)),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(action_tint.opacity(0.35))
                                    .px(px(7.))
                                    .py(px(1.))
                                    .text_size(px(10.))
                                    .text_color(action_tint)
                                    .child(action_text),
                            ),
                    )
                    .when(!def.description.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.65))
                                .child(def.description.clone()),
                        )
                    })
                    .when(!meta.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.42))
                                .child(meta),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(content(0.38))
                            .child(format!(
                                "{} · {} resource{} · never auto-executed",
                                def.entry,
                                def.resources.len(),
                                if def.resources.len() == 1 { "" } else { "s" }
                            )),
                    )
                    .child(
                        div()
                            .id("skill-import-instructions")
                            .debug_selector(|| "skill-import-instructions".into())
                            .max_h(px(140.))
                            .overflow_y_scroll()
                            .rounded_md()
                            .bg(content(0.05))
                            .p_2()
                            .text_size(px(11.5))
                            .line_height(px(17.))
                            .text_color(content(0.75))
                            .overflow_hidden()
                            .child(def.instructions.clone()),
                    )
                    .when(!def.resources.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(content(0.45))
                                .child(format!(
                                    "Resources: {}",
                                    def.resources
                                        .iter()
                                        .map(|r| r.path.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", ")
                                )),
                        )
                    })
                    .when(!candidate.warnings.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(status_warn())
                                .child(candidate.warnings.join(" · ")),
                        )
                    }),
            );
        }
        let warnings = if preview.warnings.is_empty() {
            None
        } else {
            Some(preview.warnings.join(" · "))
        };
        div()
            .id("skill-import-preview")
            .debug_selector(|| "skill-import-preview".into())
            .role(Role::Region)
            .aria_label("Skill install preview")
            .mb_4()
            .rounded_lg()
            .border_1()
            .border_color(accent_color().opacity(0.35))
            .bg(content(0.04))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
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
                                    .text_size(px(12.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Preview before install"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(content(0.45))
                                    .child(preview.source.display().to_string()),
                            ),
                    )
                    .child(
                        secondary_button("cancel-skill-install", "Cancel", false, busy)
                            .debug_selector(|| "skill-import-cancel".into())
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss_skill_preview(cx))),
                    )
                    .child(
                        crate::settings::widgets::primary_button(
                            "confirm-skill-install",
                            action_label,
                            busy || !has_changes,
                        )
                        .debug_selector(|| "skill-import-confirm".into())
                        .child(if busy { "Installing…" } else { action_label })
                        .when(!busy && has_changes, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.apply_skill_preview(cx)))
                        }),
                    ),
            )
            .children(rows)
            .when_some(warnings, |d, warnings| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(status_warn())
                        .child(warnings),
                )
            })
            .into_any_element()
    }

    fn library_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let root = self.skill_library_root();
        let mut section =
            div()
                .debug_selector(|| "skills-library".into())
                .flex()
                .flex_col()
                .gap_2()
                .pb_5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(content(0.55))
                                        .child("Installed library"),
                                )
                                .child(div().text_size(px(11.)).text_color(content(0.38)).child(
                                    if self.skill_library.loading {
                                        "loading…".into()
                                    } else {
                                        format!(
                                            "{} installed · stored in app data",
                                            self.skill_library.items.len()
                                        )
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    secondary_button(
                                        "install-skill-file",
                                        "Install file…",
                                        false,
                                        self.skill_library.busy.is_some()
                                            || self.skill_library.preview_loading,
                                    )
                                    .debug_selector(|| "settings-install-skill-file".into())
                                    .child("Install file…")
                                    .on_click(cx.listener(
                                        |this, _, _, cx| this.choose_skill_source(false, cx),
                                    )),
                                )
                                .child(
                                    secondary_button(
                                        "install-skill-folder",
                                        "Install folder…",
                                        false,
                                        self.skill_library.busy.is_some()
                                            || self.skill_library.preview_loading,
                                    )
                                    .debug_selector(|| "settings-install-skill-folder".into())
                                    .child("Install folder…")
                                    .on_click(cx.listener(
                                        |this, _, _, cx| this.choose_skill_source(true, cx),
                                    )),
                                ),
                        ),
                );
        if let Some((notice, ok)) = &self.skill_library.notice {
            let color = if *ok { status_ok() } else { status_fail() };
            section = section.child(
                div()
                    .id("skill-library-notice")
                    .debug_selector(|| "skill-library-notice".into())
                    .role(Role::Status)
                    .text_size(px(11.5))
                    .text_color(color)
                    .child(notice.clone()),
            );
        }
        if self.skill_library.preview_loading {
            section = section.child(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child("Reading skill source…"),
            );
        }
        if let Some(error) = &self.skill_library.preview_error {
            section = section.child(
                div()
                    .id("skill-import-error")
                    .debug_selector(|| "skill-import-error".into())
                    .role(Role::Alert)
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.5))
                    .text_color(status_fail())
                    .child(div().min_w_0().flex_1().child(error.clone()))
                    .child(
                        secondary_button("dismiss-skill-import-error", "Dismiss", false, false)
                            .child("Dismiss")
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss_skill_preview(cx))),
                    ),
            );
        }
        section = section.child(self.library_preview_card(cx));
        let Some(root) = root else {
            section = section.child(note(
                "Installed skills need an app data folder; file skills below still work.",
            ));
            return section.into_any_element();
        };
        if let Some(busy) = &self.skill_library.busy {
            section = section.child(
                div()
                    .debug_selector(|| "skill-library-busy".into())
                    .text_size(px(11.5))
                    .text_color(content(0.5))
                    .child(busy.clone()),
            );
        }
        if self.skill_library.loading && !self.skill_library.loaded {
            section = section.child(
                div()
                    .debug_selector(|| "skill-library-loading".into())
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child("Loading installed skills…"),
            );
            return section.into_any_element();
        }
        if let Some(error) = &self.skill_library.error {
            section = section.child(
                div()
                    .id("skill-library-error")
                    .debug_selector(|| "skill-library-error".into())
                    .role(Role::Alert)
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.5))
                    .text_color(status_fail())
                    .child(div().min_w_0().flex_1().child(error.clone()))
                    .child(
                        secondary_button("retry-skill-library", "Retry", false, false)
                            .child("Retry")
                            .on_click(cx.listener(|this, _, _, cx| this.refresh_library(cx))),
                    ),
            );
            return section.into_any_element();
        }
        if self.skill_library.items.is_empty() {
            section = section.child(
                div()
                    .debug_selector(|| "skill-library-empty".into())
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(content(0.45))
                    .child(
                        "No installed skills yet. Import a SKILL.md, a skill folder or a bundle JSON; preview it before installing. Installed skills live in Native Code's data and can be invoked as /name.",
                    ),
            );
            return section.into_any_element();
        }
        let busy = self.skill_library.busy.is_some();
        let mut rows = Vec::new();
        let items = self.skill_library.items.clone();
        let count = items.len();
        for (ix, installed) in items.into_iter().enumerate() {
            let def = installed.definition;
            let (path, display) = library_md_path(&root, &def.name);
            let enabled = !self.prefs.disabled_skill_paths.contains(&display);
            let preview_path = path.clone();
            let name = def.name.clone();
            let uninstall_name = def.name.clone();
            let confirming = self.skill_library.confirm_uninstall.as_deref() == Some(&def.name);
            let meta = [
                def.author.clone().map(|a| format!("by {a}")),
                def.source.clone().map(|s| format!("source {s}")),
                (!def.tags.is_empty()).then(|| def.tags.join(", ")),
                (!def.resources.is_empty()).then(|| {
                    format!(
                        "{} resource{}",
                        def.resources.len(),
                        if def.resources.len() == 1 { "" } else { "s" }
                    )
                }),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            let toggle_path = display.clone();
            let mut row = div()
                .id(SharedString::from(format!("settings-installed-skill-{ix}")))
                .debug_selector(move || format!("settings-installed-skill-{ix}"))
                .when(ix + 1 < count, |d| {
                    d.border_b_1().border_color(content(0.05))
                })
                .when(!enabled, |d| d.opacity(0.6))
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("installed-skill-preview")
                                .role(Role::Button)
                                .aria_label(format!("Preview {}", def.name))
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .cursor_pointer()
                                .hover(|s| s.text_color(content(1.)))
                                .child(def.name.clone()),
                        )
                        .child(status_badge(
                            format!("v{}", def.version),
                            accent_color(),
                            false,
                        ))
                        .child(if enabled {
                            status_badge("Enabled", status_ok(), false)
                        } else {
                            status_badge("Hidden", content(0.5), false)
                        })
                        .child(self.toggle(
                            "include-installed-skill",
                            format!(
                                "Include installed skill {} in Native Code catalog",
                                def.name
                            ),
                            enabled,
                            busy,
                            cx,
                            move |this, on, cx| {
                                let display = toggle_path.clone();
                                this.update(cx, |p| {
                                    p.disabled_skill_paths.retain(|p| p != &display);
                                    if !on {
                                        p.disabled_skill_paths.push(display.clone());
                                    }
                                });
                            },
                        )),
                )
                .when(!def.description.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .text_color(content(0.6))
                            .child(def.description.clone()),
                    )
                })
                .when(!meta.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(meta),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(10.5))
                                .text_color(content(0.32))
                                .child(display),
                        )
                        .child(
                            icon_action(
                                "installed-skill-preview",
                                format!("Preview skill {}", def.name),
                                "eye",
                                20.,
                                12.,
                                0.4,
                                false,
                            )
                            .debug_selector(|| "installed-skill-preview-action".into())
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.preview_skill(preview_path.clone(), cx);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            secondary_button(
                                "update-installed-skill",
                                format!("Update {} from a file", def.name),
                                false,
                                busy,
                            )
                            .child("Update…")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.skill_library.notice = None;
                                this.choose_skill_source(false, cx);
                            })),
                        )
                        .when(confirming, |d| {
                            d.child(
                                secondary_button(
                                    "cancel-uninstall-skill",
                                    "Keep skill",
                                    false,
                                    busy,
                                )
                                .child("Keep")
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.skill_library.confirm_uninstall = None;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                secondary_button(
                                    "confirm-uninstall-skill",
                                    format!("Confirm uninstall {}", def.name),
                                    true,
                                    busy,
                                )
                                .debug_selector(|| "skill-uninstall-confirm".into())
                                .child("Confirm uninstall")
                                .on_click(cx.listener({
                                    let name = uninstall_name.clone();
                                    move |this, _, _, cx| {
                                        this.uninstall_library_skill(name.clone(), cx)
                                    }
                                })),
                            )
                        })
                        .when(!confirming, |d| {
                            d.child(
                                secondary_button(
                                    "uninstall-skill",
                                    format!("Uninstall {}", def.name),
                                    true,
                                    busy,
                                )
                                .debug_selector(|| "skill-uninstall".into())
                                .child("Uninstall")
                                .on_click(cx.listener({
                                    let name = uninstall_name.clone();
                                    move |this, _, _, cx| {
                                        this.skill_library.confirm_uninstall = Some(name.clone());
                                        this.skill_library.notice = None;
                                        cx.notify();
                                    }
                                })),
                            )
                        }),
                );
            if confirming {
                row = row.child(
                    div()
                        .id("skill-uninstall-warning")
                        .debug_selector(|| "skill-uninstall-warning".into())
                        .role(Role::Alert)
                        .text_size(px(11.))
                        .text_color(content(0.5))
                        .child(format!(
                            "Remove {name} and its files from Native Code's data? Bots that reference it keep only the disabled name."
                        )),
                );
            }
            rows.push(row.into_any_element());
        }
        section
            .child(
                div()
                    .overflow_hidden()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.1))
                    .children(rows),
            )
            .into_any_element()
    }

    fn skill_create_form(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let e = self.management.as_ref().expect("open skill form");
        let name = e.name.clone();
        let busy = e.busy;
        let scope = e.scope.clone();
        let error = e.error.clone();
        let raw = name.read(cx).content.to_string();
        let valid = native_code_core::skills::is_valid_skill_name(
            &native_code_core::skills::slug_name(&raw),
        );
        let project = !self.selected_project.is_empty() && self.selected_project != "~";
        name.update(cx, |i, _| i.set_read_only(busy));
        div()
            .px(px(10.))
            .py_2()
            .child(
                div()
                    .mb_2()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(content(0.5))
                    .child("Create an editable SKILL.md."),
            )
            .child(
                div()
                    .mb_2()
                    .px_2()
                    .py(px(6.))
                    .rounded_md()
                    .bg(content(0.1))
                    .child(name),
            )
            .child(
                div().mb_2().flex().gap_1().children(
                    [
                        ("project", "Project", ".agents/skills"),
                        ("user", "Personal", "~/.agents/skills"),
                    ]
                    .into_iter()
                    .map(|(value, label, hint)| {
                        let disabled = busy || (value == "project" && !project);
                        div()
                            .id(value)
                            .role(Role::Button)
                            .aria_label(label)
                            .flex_1()
                            .min_w_0()
                            .rounded_md()
                            .px_2()
                            .py(px(6.))
                            .bg(content(if scope == value { 0.16 } else { 0.1 }))
                            .when(disabled, |d| d.opacity(0.4))
                            .text_color(content(if scope == value { 1. } else { 0.7 }))
                            .child(div().text_size(px(12.)).line_height(px(16.)).child(label))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.))
                                    .line_height(px(14.))
                                    .text_color(content(0.4))
                                    .child(hint),
                            )
                            .when(!disabled, |d| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(e) = &mut this.management {
                                            e.scope = value.into();
                                        }
                                        cx.notify();
                                    }))
                            })
                    }),
                ),
            )
            .when_some(error, |d, error| {
                d.child(
                    div()
                        .mb_2()
                        .text_size(px(12.))
                        .text_color(content(0.7))
                        .child(error),
                )
            })
            .when(!raw.trim().is_empty() && !valid, |d| {
                d.child(
                    div()
                        .mb_2()
                        .text_size(px(12.))
                        .text_color(content(0.5))
                        .child("Use lowercase letters, numbers, and hyphens."),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("cancel-skill")
                            .role(Role::Button)
                            .aria_label("Cancel")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(content(0.5))
                            .when(busy, |d| d.opacity(0.4))
                            .when(!busy, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_management(window, cx)
                                    }))
                            }),
                    )
                    .child(
                        div()
                            .id("create-skill")
                            .role(Role::Button)
                            .aria_label("Create skill")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(content(0.2))
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(content(1.))
                            .when(busy || !valid, |d| d.opacity(0.4))
                            .when(!busy && valid, |d| {
                                d.cursor_pointer().on_click(
                                    cx.listener(|this, _, _, cx| this.submit_management(cx)),
                                )
                            })
                            .child(if busy { "Creating…" } else { "Create" }),
                    ),
            )
            .into_any_element()
    }
    fn preview_skill(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        self.skill_preview = Some(path.clone());
        self.skill_preview_text = None;
        self.skill_documents.clear();
        self.skill_preview_generation += 1;
        let generation = self.skill_preview_generation;
        let work = cx.background_executor().spawn(async move {
            let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
            if size > 8 * 1024 * 1024 {
                return Err("SKILL.md is too large to preview.".into());
            }
            std::fs::read_to_string(path)
                .map(super::super::skill_document::DocumentData::new)
                .map_err(|e| format!("Could not read SKILL.md. {e}"))
        });
        self.skill_preview_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skill_preview_generation == generation {
                    this.skill_preview_text = Some(result);
                    this.skill_documents.clear();
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }
    pub(super) fn skills_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let query = self.skill_query.trim().to_lowercase();
        let library_section = self.library_section(cx);
        let skills = self
            .discovery
            .skills
            .iter()
            .filter(|s| s.provider != "library")
            .filter(|s| {
                format!(
                    "{} {} {} {}",
                    s.name,
                    s.description,
                    s.path.display(),
                    s.provider
                )
                .to_lowercase()
                .contains(&query)
            })
            .cloned()
            .collect::<Vec<_>>();
        let adding = self
            .management
            .as_ref()
            .is_some_and(|e| matches!(e.target, Target::Skill));
        let busy = self.management.as_ref().is_some_and(|e| e.busy);
        let preview_open = self
            .skill_preview
            .as_ref()
            .is_some_and(|p| self.discovery.skills.iter().any(|s| &s.path == p));
        let split = self
            .skill_surface
            .get()
            .is_some_and(|b| b.size.width >= px(768.));
        let mut list = div()
            .mx_auto()
            .w_full()
            .max_w(px(1024.))
            .pt_6()
            .pb_10()
            .map(|d| if preview_open { d.px_4() } else { d.px_8() })
            .child(page_header(
                "Skills",
                "Installed, project, personal and harness skills.",
            ))
            .child(library_section)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .pb_3()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(content(0.4))
                                    .flex_shrink_0()
                                    .child(if self.discovery_loading {
                                        "…".into()
                                    } else {
                                        format!(
                                            "{} {}",
                                            skills.len(),
                                            if skills.len() == 1 { "skill" } else { "skills" }
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .h(px(28.))
                                    .max_w(px(208.))
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(content(0.1))
                                    .px_2()
                                    .child(icon("search-01", 14.))
                                    .child(
                                        div().min_w_0().flex_1().child(self.skill_filter.clone()),
                                    ),
                            )
                            .child(
                                icon_action(
                                    "refresh-skills",
                                    "Refresh skills",
                                    "refresh-cw",
                                    24.,
                                    14.,
                                    0.45,
                                    self.discovery_loading,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if !this.discovery_loading {
                                            this.refresh(cx);
                                        }
                                    },
                                )),
                            ),
                    )
                    .child(
                        secondary_button(
                            "add-skill",
                            if adding {
                                "Close skill form"
                            } else {
                                "Add skill"
                            },
                            false,
                            busy,
                        )
                        .debug_selector(|| "settings-add-skill".into())
                        .child(if adding { "Close" } else { "Add skill" })
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this
                                .management
                                .as_ref()
                                .is_some_and(|e| matches!(e.target, Target::Skill))
                            {
                                this.close_management(window, cx);
                            } else {
                                this.open_management(Target::Skill, window, cx);
                            }
                        })),
                    ),
            );
        if adding {
            list = list.child(
                div()
                    .debug_selector(|| "settings-skill-form".into())
                    .mb_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.03))
                    .child(self.skill_create_form(cx)),
            );
        }
        if self.discovery_loading {
            list = list.child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(content(0.45))
                    .child("Loading skills…"),
            );
        } else {
            let mut rows = Vec::new();
            if skills.is_empty() {
                rows.push(
                    div()
                        .px_3()
                        .py_3()
                        .text_size(px(12.))
                        .text_color(content(0.45))
                        .child(if self.discovery.skills.is_empty() {
                            "No skills yet."
                        } else {
                            "No matching skills"
                        })
                        .into_any_element(),
                );
            }
            let count = skills.len();
            for (ix, skill) in skills.into_iter().enumerate() {
                let path = skill.path.clone();
                let skill_path = path.display().to_string();
                let enabled = !self.prefs.disabled_skill_paths.contains(&skill_path);
                let preview = path.clone();
                let copy = path.clone();
                let reveal = path.clone();
                let name = skill.name.clone();
                rows.push(
                    div()
                        .id(SharedString::from(format!("settings-skill-{ix}")))
                        .when(!enabled, |d| d.opacity(0.5))
                        .when(self.skill_preview.as_ref() == Some(&path), |d| {
                            d.bg(content(0.05))
                        })
                        .when(ix + 1 < count, |d| {
                            d.border_b_1().border_color(content(0.05))
                        })
                        .px_3()
                        .py_2()
                        .line_height(px(16.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id("preview-name")
                                        .role(Role::Button)
                                        .aria_label(format!("Preview {}", skill.name))
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .child(skill.name.clone())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.preview_skill(preview.clone(), cx);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(content(0.1))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .text_size(px(10.))
                                        .text_color(content(0.6))
                                        .child(if skill.scope == "user" {
                                            "PERSONAL"
                                        } else if skill.scope == "builtin" {
                                            "NATIVE CODE"
                                        } else {
                                            "PROJECT"
                                        }),
                                )
                                .child(
                                    div()
                                        .w(px(80.))
                                        .flex_shrink_0()
                                        .truncate()
                                        .text_right()
                                        .text_size(px(11.))
                                        .text_color(content(0.4))
                                        .child(skill.provider),
                                )
                                .child(self.toggle(
                                    "include-skill",
                                    format!("Include {} in Native Code catalog", skill.name),
                                    enabled,
                                    false,
                                    cx,
                                    move |this, on, cx| {
                                        this.update(cx, |p| {
                                            p.disabled_skill_paths.retain(|p| p != &skill_path);
                                            if !on {
                                                p.disabled_skill_paths.push(skill_path.clone());
                                            }
                                        })
                                    },
                                )),
                        )
                        .when(!skill.description.is_empty(), |d| {
                            d.child(
                                div()
                                    .mt(px(2.))
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(content(0.55))
                                    .child(skill.description),
                            )
                        })
                        .child(
                            div()
                                .mt(px(2.))
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(content(0.35))
                                        .child(path.display().to_string()),
                                )
                                .child(
                                    icon_action(
                                        "skill-preview",
                                        format!("Preview skill {name}"),
                                        "eye",
                                        20.,
                                        12.,
                                        0.4,
                                        false,
                                    )
                                    .debug_selector(|| "skill-preview-action".into())
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.preview_skill(path.clone(), cx);
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    icon_action(
                                        "skill-copy",
                                        format!("Copy path of {name}"),
                                        "copy",
                                        20.,
                                        12.,
                                        0.4,
                                        false,
                                    )
                                    .debug_selector(|| "skill-copy-action".into())
                                    .on_click(
                                        move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy.display().to_string(),
                                            ))
                                        },
                                    ),
                                )
                                .child(
                                    icon_action(
                                        "skill-reveal",
                                        format!("Reveal {name} in file explorer"),
                                        "folder-open",
                                        20.,
                                        12.,
                                        0.4,
                                        false,
                                    )
                                    .debug_selector(|| "skill-reveal-action".into())
                                    .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                                ),
                        )
                        .into_any_element(),
                );
            }
            list = list.child(
                div()
                    .overflow_hidden()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.1))
                    .children(rows),
            );
        }
        list = list.child(
            div()
                .pt_3()
                .text_size(px(11.))
                .line_height(px(16.))
                .text_color(content(0.38))
                .child("Hidden skills stay on disk but leave the picker."),
        );
        let surface = self.skill_surface.clone();
        let view = cx.weak_entity();
        let mut layout = div()
            .id("skills-surface")
            .debug_selector(|| "skills-surface".into())
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .when(!split, |d| d.flex_col())
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        let split = bounds.size.width >= px(768.);
                        let changed = surface
                            .get()
                            .is_none_or(|old| (old.size.width >= px(768.)) != split);
                        surface.set(Some(bounds));
                        if changed {
                            let view = view.clone();
                            window.on_next_frame(move |_, cx| {
                                let _ = view.update(cx, |_, cx| cx.notify());
                            });
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .id("skills-list-scroll")
                    .debug_selector(|| "skills-list-scroll".into())
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(list),
            );
        if let Some(skill) = self
            .skill_preview
            .as_ref()
            .and_then(|p| self.discovery.skills.iter().find(|s| &s.path == p))
            .cloned()
        {
            let source = self
                .prefs
                .skill_source_paths
                .contains(&skill.path.display().to_string());
            let document = self
                .skill_preview_text
                .as_ref()
                .and_then(|r| r.as_ref().ok())
                .cloned()
                .map(|data| {
                    self.skill_documents
                        .entry((skill.path.clone(), source))
                        .or_insert_with(|| {
                            cx.new(|_| {
                                super::super::skill_document::SkillDocument::new(data, source)
                            })
                        })
                        .clone()
                });
            layout = layout.child(
                div()
                    .id("skill-preview-pane")
                    .debug_selector(|| "skill-preview-pane".into())
                    .role(Role::Region)
                    .aria_label("Skill preview")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(split, |d| d.max_w(px(720.)).border_l_1())
                    .when(!split, |d| d.border_t_1())
                    .border_color(content(0.1))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px_4()
                            .pt_4()
                            .pb_2()
                            .flex_shrink_0()
                            .flex()
                            .items_start()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .text_size(px(16.))
                                    .line_height(px(24.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(skill.name),
                            )
                            .child(
                                icon_action(
                                    "close-skill-preview",
                                    "Close skill preview",
                                    "x",
                                    24.,
                                    14.,
                                    0.45,
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.skill_preview = None;
                                        window.focus(
                                            &this.skill_filter.read(cx).focus_handle(cx),
                                            cx,
                                        );
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .px_4()
                            .pt_1()
                            .pb_3()
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(content(0.1))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(content(0.5))
                                    .child(skill.path.display().to_string()),
                            )
                            .child(
                                div()
                                    .mt_3()
                                    .flex()
                                    .justify_end()
                                    .child(self.skill_mode_toggle(source, cx)),
                            ),
                    )
                    .child(div().min_w_0().min_h_0().flex_1().child(
                        if let Some(Err(error)) = &self.skill_preview_text {
                            div()
                                .px_4()
                                .py_5()
                                .id("skill-read-error")
                                .role(Role::Alert)
                                .text_size(px(12.))
                                .text_color(gpui::rgb(0xf87171))
                                .child(error.clone())
                                .into_any_element()
                        } else if let Some(document) = document {
                            document.into_any_element()
                        } else {
                            note("Loading skill…")
                        },
                    )),
            );
        }
        vec![layout.into_any_element()]
    }
    fn skill_mode_toggle(&self, source: bool, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("skill-document-mode")
            .role(Role::TabList)
            .aria_label("Markdown view")
            .flex()
            .rounded_md()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.1))
            .p(px(2.))
            .children(
                [(false, "Preview"), (true, "Source")]
                    .into_iter()
                    .map(|(value, label)| {
                        div()
                            .id(label)
                            .debug_selector(move || {
                                format!("settings-skill-document-{}", label.to_lowercase())
                            })
                            .role(Role::Tab)
                            .aria_label(label)
                            .aria_selected(source == value)
                            .rounded(px(4.))
                            .px_2()
                            .py(px(2.))
                            .text_size(px(11.))
                            .line_height(px(16.))
                            .text_color(content(if source == value { 1. } else { 0.45 }))
                            .when(source == value, |d| d.bg(content(0.12)))
                            .cursor_pointer()
                            .hover(|s| s.text_color(content(0.8)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(path) = &this.skill_preview {
                                    let path = path.display().to_string();
                                    this.update(cx, |p| {
                                        p.skill_source_paths.retain(|s| s != &path);
                                        if value {
                                            p.skill_source_paths.push(path);
                                        }
                                    });
                                }
                            }))
                    }),
            )
            .into_any_element()
    }
}

fn report_notice(report: &InstallReport) -> String {
    report.summary()
}
