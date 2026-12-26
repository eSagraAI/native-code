use crate::{
    settings::{
        SettingsView,
        data::Skill,
        management::Target,
        widgets::{
            self, Choice, Tone, confirm, empty, field, form, form_actions, icon_action, labelled,
            loading, note, notice, primary_button, search_box, secondary_button, status_badge,
        },
    },
    theme::*,
};
use gpui::{
    AnyElement, ClipboardItem, Context, Focusable, Role, SharedString, Task, div, prelude::*, px,
};
/// The height of one skill in its list.
const ROW: f32 = 58.;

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
                    .border_t_1()
                    .border_color(content(0.05))
                    .pt_3()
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
                            .child(status_badge(action_text, action_tint, false)),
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
                            .text_size(px(11.))
                            .text_color(content(0.38))
                            .child(format!(
                                "{} resource{} · nothing runs on install",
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
            .mb(px(30.))
            .rounded_xl()
            .border_1()
            .border_color(content(0.14))
            .bg(content(0.04))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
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
                                    .child("Install this?"),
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
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss_skill_preview(cx))),
                    )
                    .child(
                        primary_button(
                            "confirm-skill-install",
                            if busy { "Installing…" } else { action_label },
                            busy || !has_changes,
                        )
                        .debug_selector(|| "skill-import-confirm".into())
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

    /// Install, refresh and New skill, beside the page's name.
    pub(super) fn skills_actions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let adding = self.adding_skill();
        let busy = self.management.as_ref().is_some_and(|e| e.busy);
        let installing = self.skill_library.busy.is_some() || self.skill_library.preview_loading;
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                icon_action(
                    "refresh-skills",
                    "Refresh skills",
                    "refresh-cw",
                    28.,
                    14.,
                    0.55,
                    self.discovery_loading,
                )
                .tooltip(widgets::tooltip("Refresh"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.discovery_loading {
                        this.refresh(cx);
                    }
                })),
            )
            .child(self.menu_button(
                "settings-install-skill",
                "Install",
                installing,
                vec![
                    Choice::new(
                        "settings-install-skill-file",
                        "From a file…",
                        "file",
                        |this, _, cx| this.choose_skill_source(false, cx),
                    ),
                    Choice::new(
                        "settings-install-skill-folder",
                        "From a folder…",
                        "folder-01",
                        |this, _, cx| this.choose_skill_source(true, cx),
                    ),
                ],
                cx,
            ))
            .child(
                if adding {
                    secondary_button("add-skill", "Close", false, busy)
                        .aria_label("Close skill form")
                } else {
                    primary_button("add-skill", "New skill", busy)
                }
                .debug_selector(|| "settings-add-skill".into())
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.adding_skill() {
                        this.close_management(window, cx);
                    } else {
                        this.open_management(Target::Skill, window, cx);
                    }
                })),
            )
            .into_any_element()
    }

    fn adding_skill(&self) -> bool {
        self.management
            .as_ref()
            .is_some_and(|e| matches!(e.target, Target::Skill))
    }

    /// The skills installed into Native Code itself, and what an install in
    /// progress has to say. Nothing at all while there are none.
    fn library_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut section = div()
            .debug_selector(|| "skills-library".into())
            .flex()
            .flex_col();
        if let Some((text, ok)) = &self.skill_library.notice {
            section = section.child(notice(
                "skill-library-notice",
                if *ok { Tone::Good } else { Tone::Bad },
                text.clone(),
                None,
            ));
        }
        if self.skill_library.preview_loading {
            section = section.child(notice(
                "skill-import-loading",
                Tone::Info,
                "Reading the skill…",
                None,
            ));
        }
        if let Some(error) = &self.skill_library.preview_error {
            let dismiss = secondary_button("dismiss-skill-import-error", "Dismiss", false, false)
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_skill_preview(cx)))
                .into_any_element();
            section = section.child(notice(
                "skill-import-error",
                Tone::Bad,
                error.clone(),
                Some(dismiss),
            ));
        }
        section = section.child(self.library_preview_card(cx));
        let Some(root) = self.skill_library_root() else {
            return section.into_any_element();
        };
        if let Some(busy) = &self.skill_library.busy {
            section = section.child(notice("skill-library-busy", Tone::Info, busy.clone(), None));
        }
        if let Some(error) = &self.skill_library.error {
            let retry = secondary_button("retry-skill-library", "Retry", false, false)
                .on_click(cx.listener(|this, _, _, cx| this.refresh_library(cx)))
                .into_any_element();
            return section
                .child(notice(
                    "skill-library-error",
                    Tone::Bad,
                    error.clone(),
                    Some(retry),
                ))
                .into_any_element();
        }
        if self.skill_library.items.is_empty() {
            return section.into_any_element();
        }
        let items = self.skill_library.items.clone();
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(ix, installed)| self.installed_skill(ix, installed, &root, cx))
            .collect();
        section
            .child(
                div()
                    .pb(px(30.))
                    .child(self.group(None, true, "Installed", None, None, rows)),
            )
            .into_any_element()
    }

    fn installed_skill(
        &self,
        ix: usize,
        installed: InstalledSkill,
        root: &std::path::Path,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.skill_library.busy.is_some();
        let def = installed.definition;
        let (path, display) = library_md_path(root, &def.name);
        let enabled = !self.prefs.disabled_skill_paths.contains(&display);
        let name = def.name.clone();
        let confirming = self.skill_library.confirm_uninstall.as_deref() == Some(&def.name);
        let facts = [
            Some(format!("v{}", def.version)),
            def.author.clone().map(|a| format!("by {a}")),
            def.source.clone().map(|s| format!("from {s}")),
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
        let toggle = self.toggle(
            "include-installed-skill",
            format!("Offer {name} to agents"),
            enabled,
            busy,
            cx,
            move |this, on, cx| {
                let display = display.clone();
                this.update(cx, |p| {
                    p.disabled_skill_paths.retain(|p| p != &display);
                    if !on {
                        p.disabled_skill_paths.push(display.clone());
                    }
                });
            },
        );
        let (preview, uninstall) = (path.clone(), name.clone());
        let menu = self.more_menu(
            SharedString::from(format!("settings-installed-skill-more-{ix}")),
            format!("More for {name}"),
            busy,
            vec![
                Choice::new(
                    "installed-skill-preview",
                    "Preview",
                    "eye",
                    move |this, _, cx| this.preview_skill(preview.clone(), cx),
                ),
                Choice::new(
                    "update-installed-skill",
                    "Update from a file…",
                    "refresh-cw",
                    |this, _, cx| {
                        this.skill_library.notice = None;
                        this.choose_skill_source(false, cx);
                    },
                ),
                Choice::new(
                    "skill-uninstall",
                    "Uninstall…",
                    "trash",
                    move |this, _, cx| {
                        this.skill_library.confirm_uninstall = Some(uninstall.clone());
                        this.skill_library.notice = None;
                        cx.notify();
                    },
                )
                .danger(),
            ],
            cx,
        );
        let label = div()
            .flex()
            .items_baseline()
            .gap_2()
            .child(div().flex_shrink_0().child(name.clone()))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5))
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(content(0.4))
                    .child(facts),
            );
        div()
            .id(SharedString::from(format!("settings-installed-skill-{ix}")))
            .debug_selector(move || format!("settings-installed-skill-{ix}"))
            .child(self.row(
                None,
                ix == 0,
                label,
                (!def.description.is_empty()).then(|| def.description.clone().into()),
                vec![toggle, menu],
            ))
            .when(confirming, |d| {
                d.child(
                    confirm(
                        format!("Uninstall {name}? Its files are removed from Native Code."),
                        vec![
                            secondary_button("cancel-uninstall-skill", "Keep", false, busy)
                                .aria_label("Keep skill")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.skill_library.confirm_uninstall = None;
                                    cx.notify();
                                }))
                                .into_any_element(),
                            secondary_button("confirm-uninstall-skill", "Uninstall", true, busy)
                                .aria_label(format!("Confirm uninstall {name}"))
                                .debug_selector(|| "skill-uninstall-confirm".into())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.uninstall_library_skill(name.clone(), cx)
                                }))
                                .into_any_element(),
                        ],
                    )
                    .debug_selector(|| "skill-uninstall-warning".into()),
                )
            })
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
        let problem = error.or_else(|| {
            (!raw.trim().is_empty() && !valid)
                .then(|| "Use lowercase letters, numbers, and hyphens.".to_owned())
        });
        let place = if project {
            div()
                .flex()
                .child(self.segmented(
                    "skill-scope",
                    "Where the skill lives",
                    &scope,
                    &[("project", "This project"), ("user", "All projects")],
                    cx,
                    move |this, value, cx| {
                        if let Some(e) = &mut this.management
                            && !e.busy
                        {
                            e.scope = value.into();
                        }
                        cx.notify();
                    },
                ))
                .into_any_element()
        } else {
            div()
                .text_size(px(12.5))
                .text_color(content(0.6))
                .child("All projects")
                .into_any_element()
        };
        let where_to = if scope == "project" {
            ".agents/skills"
        } else {
            "~/.agents/skills"
        };
        let ready = !busy && valid;
        form(vec![
            labelled("Name", field(name)).into_any_element(),
            labelled(
                widgets::titled("Available in", format!("Creates SKILL.md in {where_to}.")),
                place,
            )
            .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(12.))
                        .text_color(status_warn())
                        .children(problem),
                )
                .child(form_actions(vec![
                    secondary_button("cancel-skill", "Cancel", false, busy)
                        .when(!busy, |d| {
                            d.on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.close_management(window, cx)
                                }),
                            )
                        })
                        .into_any_element(),
                    primary_button(
                        "create-skill",
                        if busy { "Creating…" } else { "Create" },
                        !ready,
                    )
                    .aria_label("Create skill")
                    .when(ready, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.submit_management(cx)))
                    })
                    .into_any_element(),
                ]))
                .into_any_element(),
        ])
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
        let title = self.page_title(cx);
        let library_section = self.library_section(cx);
        // Indices, not copies: a project can bring hundreds of skills and the
        // list builds only the few on screen.
        let shown: Vec<usize> = self
            .discovery
            .skills
            .iter()
            .enumerate()
            .filter(|(_, s)| s.provider != "library")
            .filter(|(_, s)| {
                query.is_empty()
                    || format!(
                        "{} {} {} {}",
                        s.name,
                        s.description,
                        s.path.display(),
                        s.provider
                    )
                    .to_lowercase()
                    .contains(&query)
            })
            .map(|(ix, _)| ix)
            .collect();
        let split = self
            .skill_surface
            .get()
            .is_some_and(|b| b.size.width >= px(768.));
        let narrow = self.narrow();
        let mut list = div()
            .mx_auto()
            .w_full()
            .max_w(px(widgets::COLUMN))
            .map(|d| {
                if narrow {
                    d.px_4().pt_5().pb(px(40.))
                } else {
                    d.px_7().pt(px(36.)).pb(px(72.))
                }
            })
            .child(title);
        if self.adding_skill() {
            list = list.child(
                widgets::card()
                    .debug_selector(|| "settings-skill-form".into())
                    .mb(px(30.))
                    .child(self.skill_create_form(cx)),
            );
        }
        let heading = widgets::group_title(
            widgets::titled(
                if self.skill_library.items.is_empty() {
                    "Your skills"
                } else {
                    "From your folders"
                },
                "Switched off, a skill stays on disk but agents no longer see it.",
            ),
            None,
            Some(
                search_box(self.skill_filter.clone())
                    .w(px(200.))
                    .into_any_element(),
            ),
        );
        let rows = if self.discovery_loading {
            loading("Loading skills…")
        } else if shown.is_empty() {
            if query.is_empty() {
                empty(
                    "sparkles",
                    "No skills yet",
                    Some("Create one or install one from a file.".into()),
                    None,
                )
                .into_any_element()
            } else {
                note("No matching skills")
            }
        } else {
            self.windowed_rows("skills", shown.len(), ROW, cx, |ix, cx| {
                self.skill_row(ix, &self.discovery.skills[shown[ix]], cx)
            })
        };
        list = list
            .child(library_section)
            .child(heading)
            .child(widgets::card().child(rows));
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
    fn skill_row(&self, ix: usize, skill: &Skill, cx: &mut Context<Self>) -> AnyElement {
        let path = skill.path.clone();
        let key = path.display().to_string();
        let enabled = !self.prefs.disabled_skill_paths.contains(&key);
        let open = self.skill_preview.as_ref() == Some(&path);
        let name = SharedString::from(skill.name.clone());
        let from = match skill.scope.as_str() {
            "user" => "Personal",
            "builtin" => "Native Code",
            _ => "Project",
        };
        let toggle = self.toggle(
            "include-skill",
            format!("Offer {name} to agents"),
            enabled,
            false,
            cx,
            {
                let key = key.clone();
                move |this, on, cx| {
                    this.update(cx, |p| {
                        p.disabled_skill_paths.retain(|p| p != &key);
                        if !on {
                            p.disabled_skill_paths.push(key.clone());
                        }
                    })
                }
            },
        );
        let (preview, reveal) = (path.clone(), path);
        let menu = self.more_menu(
            SharedString::from(format!("settings-skill-more-{ix}")),
            format!("More for {name}"),
            false,
            vec![
                Choice::new("skill-copy-action", "Copy path", "copy", move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(key.clone()))
                }),
                Choice::new(
                    "skill-reveal-action",
                    "Show in folder",
                    "folder-open",
                    move |_, _, cx| cx.reveal_path(&reveal),
                ),
            ],
            cx,
        );
        div()
            .id(SharedString::from(format!("settings-skill-{ix}")))
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .pr_4()
            .when(open, |d| d.bg(content(0.05)))
            .child(
                div()
                    .id("preview-name")
                    .debug_selector(move || format!("settings-skill-preview-{ix}"))
                    .role(Role::Button)
                    .aria_label(format!("Preview {name}"))
                    .min_w_0()
                    .flex_1()
                    .h_full()
                    .pl_4()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .rounded_lg()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .when(!enabled, |d| d.opacity(0.5))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(19.))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.5))
                                    .text_color(content(0.4))
                                    .child(format!("{from} · {}", skill.provider)),
                            ),
                    )
                    .when(!skill.description.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.45))
                                .child(skill.description.clone()),
                        )
                    })
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.preview_skill(preview.clone(), cx)),
                    ),
            )
            .child(toggle)
            .child(menu)
            .into_any_element()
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
