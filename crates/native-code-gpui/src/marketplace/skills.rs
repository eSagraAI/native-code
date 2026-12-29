//! Marketplace → Skills: installed library skills and file skills discovered in
//! the project, user and harness folders. Install, update, uninstall and the
//! global enable toggle reuse the same core library as Settings → Skills.
use super::*;
use native_code_core::skills::catalog::{
    self, CatalogSkill, SKILL_COLLECTIONS, SkillSort, normalize_collection,
};
use native_code_core::skills::library::{self, ImportPreview, InstallAction, InstallReport};
use std::path::Path;

#[derive(Default)]
pub(crate) struct SkillsState {
    pub loading: bool,
    pub loaded: bool,
    pub items: Vec<CatalogSkill>,
    pub error: Option<String>,
    pub notice: Option<(String, bool)>,
    pub busy: Option<String>,
    pub query: String,
    pub category: String,
    pub sort: SkillSort,
    pub import_preview: Option<ImportPreview>,
    pub import_loading: bool,
    pub import_error: Option<String>,
    pub confirm_uninstall: Option<String>,
    pub detail_text: Option<(String, Result<String, String>)>,
    pub detail_generation: u64,
    pub generation: u64,
    /// Bumped whenever `items` content changes, to invalidate derived caches.
    pub revision: u64,
    pub task: Option<Task<()>>,
    pub detail_task: Option<Task<()>>,
    pub disabled_paths: Vec<String>,
}

/// Lowercased search haystacks over the current Skills items.
pub(crate) struct SkillsIndex {
    revision: u64,
    len: usize,
    haystacks: Vec<String>,
}

/// One rendered group of Skills cards (already capped to the visible slice).
pub(crate) struct SkillSection {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) total: usize,
    pub(super) skills: Vec<CatalogSkill>,
}

/// Everything the Skills tab derives from its items and filters. Rebuilt only
/// when the items revision, query, collection, sort or page size changes.
pub(crate) struct SkillsDerived {
    pub(super) revision: u64,
    pub(super) len: usize,
    pub(super) query: String,
    pub(super) category: String,
    pub(super) sort: SkillSort,
    pub(super) page: usize,
    pub(super) counts: Vec<(&'static str, &'static str, usize)>,
    pub(super) total: usize,
    pub(super) installed: usize,
    pub(super) filtered_count: usize,
    pub(super) visible_filtered_count: usize,
    pub(super) sections: Vec<SkillSection>,
    pub(super) has_query: bool,
    pub(super) active_category: String,
    pub(super) remaining: usize,
}

fn collection_rank(collection: &str) -> u8 {
    match collection {
        "installed" => 0,
        "project" => 1,
        "personal" => 2,
        _ => 3,
    }
}

fn sort_skill_refs(skills: &mut [&CatalogSkill], sort: SkillSort) {
    match sort {
        SkillSort::Default => skills.sort_by_cached_key(|skill| {
            (
                collection_rank(&skill.collection),
                skill.name.to_lowercase(),
                skill.id.clone(),
            )
        }),
        SkillSort::Name => skills.sort_by_cached_key(|skill| {
            (
                skill.name.to_lowercase(),
                collection_rank(&skill.collection),
                skill.id.clone(),
            )
        }),
    }
}

fn report_notice(report: &InstallReport) -> String {
    let mut text = report.summary();
    if !report.notes.is_empty() {
        if !text.is_empty() {
            text.push_str(" · ");
        }
        text.push_str(&report.notes.join(" · "));
    }
    text
}

impl Marketplace {
    pub(crate) fn refresh_skills(&mut self, cx: &mut Context<Self>) {
        let generation = self.skills.generation.wrapping_add(1);
        self.skills.generation = generation;
        self.skills.loading = true;
        self.skills.error = None;
        cx.notify();
        let scope = self.skill_scope.clone();
        let work = cx.background_executor().spawn(async move { scope.load() });
        self.skills.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skills.generation != generation {
                    return;
                }
                this.skills.loading = false;
                this.skills.loaded = true;
                match result {
                    Ok(items) => {
                        this.skills.items = items;
                        this.skills.revision = this.skills.revision.wrapping_add(1);
                        this.skills.error = None;
                    }
                    Err(error) => {
                        this.skills.error = Some(error);
                    }
                }
                if let Some(MarketplaceDetail::Skill(id)) = &this.detail {
                    let id = id.clone();
                    match this
                        .skills
                        .items
                        .iter()
                        .find(|skill| skill.id == id)
                        .cloned()
                    {
                        Some(skill) => {
                            if let Some(instructions) = skill.instructions {
                                this.ensure_skill_document(&id, instructions, cx);
                            }
                        }
                        None => {
                            this.detail = None;
                            this.skill_doc = None;
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    fn ensure_skill_document(&mut self, id: &str, text: String, cx: &mut Context<Self>) {
        self.skill_doc = Some((
            id.to_owned(),
            cx.new(|_| SkillDocument::from_text(text, false)),
        ));
    }

    pub(crate) fn start_skill_detail(&mut self, id: String, cx: &mut Context<Self>) {
        self.tab = MarketplaceTab::Skills;
        self.detail = Some(MarketplaceDetail::Skill(id.clone()));
        self.connectors.open_menu = None;
        self.skills.confirm_uninstall = None;
        self.scroll.scroll_to_item(0);
        let Some(skill) = self
            .skills
            .items
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        else {
            cx.notify();
            return;
        };
        if let Some(instructions) = skill.instructions.clone() {
            self.ensure_skill_document(&id, instructions, cx);
            cx.notify();
            return;
        }
        if let Some((cached_id, result)) = self.skills.detail_text.clone() {
            match result {
                Ok(text) if cached_id == id => {
                    self.ensure_skill_document(&id, text, cx);
                    cx.notify();
                    return;
                }
                Err(_) if cached_id == id => {
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }
        self.skill_doc = None;
        self.skills.detail_generation = self.skills.detail_generation.wrapping_add(1);
        let generation = self.skills.detail_generation;
        let path = skill.path.clone();
        let work = cx
            .background_executor()
            .spawn(async move { catalog::read_skill_text(&path) });
        self.skills.detail_task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skills.detail_generation != generation {
                    return;
                }
                if let Ok(text) = &result
                    && this
                        .detail
                        .as_ref()
                        .is_some_and(|detail| *detail == MarketplaceDetail::Skill(id.clone()))
                {
                    this.ensure_skill_document(&id, text.clone(), cx);
                }
                this.skills.detail_text = Some((id.clone(), result));
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn toggle_skill(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(skill) = self
            .skills
            .items
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
        else {
            return;
        };
        let enabled = !skill.enabled;
        let path = skill.path.clone();
        self.skill_scope
            .disabled_paths
            .retain(|entry| entry != &path);
        if !enabled {
            self.skill_scope.disabled_paths.push(path.clone());
        }
        self.skills.disabled_paths = self.skill_scope.disabled_paths.clone();
        if let Some(item) = self.skills.items.iter_mut().find(|item| item.id == id) {
            item.enabled = enabled;
        }
        self.skills.revision = self.skills.revision.wrapping_add(1);
        cx.emit(MarketplaceEvent::SetSkillEnabled { path, enabled });
        cx.notify();
    }

    pub(crate) fn inspect_skill_source(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.skills.notice = None;
        self.skills.import_error = None;
        self.skills.import_preview = None;
        self.skills.confirm_uninstall = None;
        let Some(root) = self.skill_scope.library_root.clone() else {
            self.skills.import_error =
                Some("Installed skills are unavailable without an app data folder.".into());
            cx.notify();
            return;
        };
        self.skills.import_loading = true;
        let generation = self.skills.generation.wrapping_add(1);
        self.skills.generation = generation;
        let work = cx
            .background_executor()
            .spawn(async move { library::inspect_source(&root, &path) });
        self.skills.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skills.generation != generation {
                    return;
                }
                this.skills.import_loading = false;
                match result {
                    Ok(preview) => {
                        this.skills.import_preview = Some(preview);
                        this.skills.import_error = None;
                    }
                    Err(error) => this.skills.import_error = Some(error),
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
                let _ = this.update(cx, |this, cx| this.inspect_skill_source(path, cx));
            }
        })
        .detach();
    }

    fn dismiss_skill_import(&mut self, cx: &mut Context<Self>) {
        self.skills.import_preview = None;
        self.skills.import_error = None;
        self.skills.import_loading = false;
        cx.notify();
    }

    fn apply_skill_import(&mut self, cx: &mut Context<Self>) {
        let Some(preview) = self.skills.import_preview.clone() else {
            return;
        };
        let definitions: Vec<_> = preview
            .candidates
            .iter()
            .filter(|candidate| !matches!(candidate.action, InstallAction::Unchanged))
            .map(|candidate| candidate.definition.clone())
            .collect();
        if definitions.is_empty() {
            self.skills.notice = Some((
                "Already up to date; bump the skill version to update it.".into(),
                true,
            ));
            self.dismiss_skill_import(cx);
            return;
        }
        let Some(root) = self.skill_scope.library_root.clone() else {
            self.skills.import_error =
                Some("Installed skills are unavailable without an app data folder.".into());
            cx.notify();
            return;
        };
        self.skills.busy = Some("Installing skills…".into());
        self.skills.notice = None;
        self.skills.import_error = None;
        cx.notify();
        let generation = self.skills.generation;
        let work = cx.background_executor().spawn(async move {
            library::install(&root, &definitions, native_code_core::time::now_ms())
        });
        self.skills.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skills.generation != generation {
                    return;
                }
                this.skills.busy = None;
                match result {
                    Ok(report) => {
                        this.skills.notice = Some((report_notice(&report), false));
                        this.skills.import_preview = None;
                        this.skills.import_error = None;
                        this.refresh_skills(cx);
                    }
                    Err(error) => {
                        this.skills.import_error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn uninstall_skill(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(root) = self.skill_scope.library_root.clone() else {
            return;
        };
        self.skills.confirm_uninstall = None;
        self.skills.busy = Some(format!("Uninstalling {name}…"));
        self.skills.notice = None;
        cx.notify();
        let generation = self.skills.generation;
        let target = name.clone();
        let work = cx
            .background_executor()
            .spawn(async move { library::uninstall(&root, &target) });
        self.skills.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.skills.generation != generation {
                    return;
                }
                this.skills.busy = None;
                match result {
                    Ok(()) => {
                        this.skills.notice = Some((format!("Uninstalled {name}"), false));
                        if this.detail.as_ref().is_some_and(|detail| {
                            matches!(detail, MarketplaceDetail::Skill(id) if id == &format!("library-{name}"))
                        }) {
                            this.detail = None;
                            this.skill_doc = None;
                        }
                        this.refresh_skills(cx);
                    }
                    Err(error) => {
                        this.skills.notice = Some((error, true));
                    }
                }
                cx.notify();
            });
        }));
    }

    fn skill_notice_banner(&self) -> Option<AnyElement> {
        let (message, error) = self.skills.notice.clone()?;
        let tint = if error { status_fail() } else { status_ok() };
        Some(
            div()
                .id("marketplace-skills-notice")
                .debug_selector(|| "marketplace-skills-notice".into())
                .role(if error {
                    gpui::Role::Alert
                } else {
                    gpui::Role::Status
                })
                .mb_3()
                .rounded_lg()
                .border_1()
                .border_color(tint.opacity(0.35))
                .bg(tint.opacity(0.08))
                .px_3()
                .py_2()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(if error { tint } else { content(0.8) })
                .child(message)
                .into_any_element(),
        )
    }

    fn skill_busy_banner(&self) -> Option<AnyElement> {
        let busy = self.skills.busy.clone()?;
        Some(
            div()
                .id("marketplace-skills-busy")
                .debug_selector(|| "marketplace-skills-busy".into())
                .role(gpui::Role::Status)
                .mb_3()
                .flex()
                .items_center()
                .gap_2()
                .rounded_lg()
                .border_1()
                .border_color(content(0.08))
                .bg(content(0.025))
                .px_3()
                .py_2()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.67))
                .child(spinner_icon(
                    "marketplace-skills-busy-spinner",
                    content(0.65),
                    13.,
                ))
                .child(busy)
                .into_any_element(),
        )
    }

    fn skill_error_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let error = self.skills.error.clone()?;
        let retry = secondary_button("marketplace-skills-retry", "Try again", false, false)
            .debug_selector(|| "marketplace-skills-retry".into());
        let retry = activate_on_key(retry, cx, |this, cx| this.refresh_skills(cx));
        Some(
            div()
                .id("marketplace-skills-error")
                .debug_selector(|| "marketplace-skills-error".into())
                .role(gpui::Role::Alert)
                .mb_3()
                .rounded_lg()
                .border_1()
                .border_color(status_fail().opacity(0.35))
                .bg(status_fail().opacity(0.08))
                .px_3()
                .py_2()
                .flex()
                .items_center()
                .gap_3()
                .child(icon("alert-circle", 15.).text_color(status_fail()))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(status_fail())
                        .child(error),
                )
                .child(retry)
                .into_any_element(),
        )
    }

    fn skill_search_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let input = self.connectors_input("skills-filter", cx);
        let has_query = !self.skills.query.trim().is_empty();
        let clear = div()
            .id("marketplace-skills-clear-search")
            .debug_selector(|| "marketplace-skills-clear-search".into())
            .role(gpui::Role::Button)
            .aria_label("Clear skill search")
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border_1()
            .border_color(content(0.0))
            .text_color(content(0.66))
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .tooltip(tooltip("Clear search"))
            .child(icon("x", 12.));
        let clear = activate_on_key(clear, cx, |this, cx| {
            this.skills.query.clear();
            if let Some(input) = this.fields.get("skills-filter") {
                input.update(cx, |input, cx| input.set_text(String::new(), cx));
            }
            cx.notify();
        });
        div()
            .debug_selector(|| "marketplace-skills-filter".into())
            .flex()
            .items_center()
            .gap_2()
            .h(px(42.))
            .min_w(px(220.))
            .flex_1()
            .rounded_full()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.03))
            .pl(px(14.))
            .pr(px(8.))
            .child(icon("search-01", 16.).text_color(content(0.64)))
            .child(div().min_w_0().flex_1().child(input))
            .when(has_query, |d| d.child(clear))
            .into_any_element()
    }

    fn skill_sort_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let sort = self.skills.sort;
        let button = div()
            .id("marketplace-skills-sort")
            .debug_selector(|| "marketplace-skills-sort".into())
            .role(gpui::Role::Button)
            .aria_label(format!(
                "Sort skills: {}. Press to switch to {}.",
                sort.label(),
                sort.next().label()
            ))
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .h(px(42.))
            .px(px(14.))
            .rounded_full()
            .border_1()
            .border_color(content(0.1))
            .bg(content(0.02))
            .text_size(px(12.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.74))
            .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
            .child(icon("chevrons-up-down", 14.).text_color(content(0.72)))
            .child(format!("Sort: {}", sort.label()));
        activate_on_key(button, cx, |this, cx| {
            this.skills.sort = this.skills.sort.next();
            cx.notify();
        })
        .into_any_element()
    }

    fn skill_glyph(skill: &CatalogSkill, side: f32) -> AnyElement {
        let glyph = if skill.installed() {
            "sparkles"
        } else {
            "file"
        };
        div()
            .size(px(side))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.09))
            .bg(content(0.045))
            .when(!skill.enabled, |d| d.opacity(0.55))
            .child(icon(glyph, side * 0.48).text_color(content(0.74)))
            .into_any_element()
    }

    fn skill_card(&mut self, skill: &CatalogSkill, cx: &mut Context<Self>) -> AnyElement {
        let id = skill.id.clone();
        let name = skill.name.clone();
        let enabled = skill.enabled;
        let toggle_label = if enabled { "Disable" } else { "Enable" };
        let toggle = secondary_button_with_leading(
            SharedString::from(format!("skill-toggle-{}", skill.id)),
            toggle_label,
            icon(if enabled { "x" } else { "check" }, 12.),
            false,
            false,
        )
        .aria_label(format!("{toggle_label} {name} for agents"))
        .debug_selector({
            let id = skill.id.clone();
            move || format!("marketplace-skill-toggle-{id}")
        })
        .h(px(28.))
        .px(px(10.))
        .rounded_full()
        .on_click(cx.listener({
            let id = id.clone();
            move |this, _, _, cx| this.toggle_skill(&id, cx)
        }));
        let details = div()
            .id(SharedString::from(format!("skill-details-{}", skill.id)))
            .debug_selector({
                let id = skill.id.clone();
                move || format!("marketplace-skill-details-{id}")
            })
            .role(gpui::Role::Button)
            .aria_label(format!("View details for {name}"))
            .flex()
            .items_center()
            .gap_1()
            .h(px(28.))
            .px_2()
            .rounded_full()
            .border_1()
            .border_color(content(0.0))
            .text_size(px(11.5))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(content(0.74))
            .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
            .child("Details")
            .child(icon("chevron-right", 12.).text_color(content(0.65)));
        let details = activate_on_key(details, cx, {
            let id = id.clone();
            move |this, cx| this.start_skill_detail(id.clone(), cx)
        });
        let meta = match (skill.version.as_deref(), skill.installed()) {
            (Some(version), true) => {
                let extra = skill.tags.first().cloned().or_else(|| skill.author.clone());
                match extra {
                    Some(extra) => format!("v{version} · {extra}"),
                    None => format!("v{version} · Installed"),
                }
            }
            _ => format!(
                "{} · {}",
                crate::marketplace::catalog_collection_label(&skill.collection),
                skill.provider
            ),
        };
        let status = if enabled {
            status_badge("Enabled", ok_ink(), true)
        } else {
            status_badge("Off", content(0.66), false)
        };
        div()
            .id(SharedString::from(format!(
                "marketplace-skill-{}",
                skill.id
            )))
            .debug_selector({
                let id = skill.id.clone();
                move || format!("marketplace-skill-card-{id}")
            })
            .relative()
            .w_full()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .gap_3()
            .min_h(px(176.))
            .rounded_xl()
            .border_1()
            .border_color(content(if enabled { 0.09 } else { 0.06 }))
            .bg(content(0.024))
            .p(px(14.))
            .hover(|s| s.border_color(content(0.18)).bg(content(0.04)))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .min_w_0()
                    .child(Self::skill_glyph(skill, 38.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .line_height(px(18.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(if enabled { 0.96 } else { 0.68 }))
                                            .child(name),
                                    )
                                    .child(status),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .text_color(content(0.69))
                                    .child(meta),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(17.5))
                    .text_color(content(0.71))
                    .line_clamp(2)
                    .min_h(px(35.))
                    .child(skill.description.clone()),
            )
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_1()
                    .border_t_1()
                    .border_color(content(0.05))
                    .child(toggle)
                    .child(details),
            )
            .into_any_element()
    }

    fn skill_loading_skeleton(&self, cols: u16) -> AnyElement {
        let cards: Vec<AnyElement> = (0..6)
            .map(|ix| {
                div()
                    .w_full()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.07))
                    .bg(content(0.02))
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(skeleton_tile(SharedString::from(format!(
                                "skills-skeleton-tile-{ix}"
                            ))))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(skeleton_bar(
                                        SharedString::from(format!("skills-skeleton-name-{ix}")),
                                        120.,
                                        9.,
                                    ))
                                    .child(skeleton_bar(
                                        SharedString::from(format!("skills-skeleton-meta-{ix}")),
                                        80.,
                                        7.,
                                    )),
                            ),
                    )
                    .child(skeleton_bar(
                        SharedString::from(format!("skills-skeleton-desc-{ix}")),
                        200.,
                        8.,
                    ))
                    .child(skeleton_bar(
                        SharedString::from(format!("skills-skeleton-desc2-{ix}")),
                        150.,
                        8.,
                    ))
                    .into_any_element()
            })
            .collect();
        div()
            .id("marketplace-skills-loading")
            .debug_selector(|| "marketplace-skills-loading".into())
            .role(gpui::Role::Status)
            .aria_label("Loading skills")
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.68))
                    .child("Loading skills…"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .children(card_rows(cards, usize::from(cols))),
            )
            .into_any_element()
    }

    fn skill_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.skills.query.trim().to_owned();
        let active_category = normalize_collection(&self.skills.category);
        let filtering = !query.is_empty() || active_category != "all";
        let empty = if filtering {
            let (title, detail) = if !query.is_empty() {
                (
                    format!("No skills match “{query}”"),
                    "Try another name, tag, source or collection, or clear the filters.".to_owned(),
                )
            } else {
                (
                    "No skills in this collection yet".to_owned(),
                    "Pick another collection or clear the filters to see every skill.".to_owned(),
                )
            };
            crate::primitives::EmptyState::new("search-01", title, detail).action(
                crate::primitives::action_button(
                    "marketplace-skills-empty-clear",
                    "Clear filters",
                    true,
                    cx.listener(|this, _, _, cx| this.skills_clear_filters(cx)),
                )
                .debug_selector(|| "marketplace-skills-clear-filters".into()),
            )
        } else {
            crate::primitives::EmptyState::new(
                "sparkles",
                "No skills yet",
                "Install a SKILL.md, a bundle or a folder to make reusable instructions available to your agents.",
            )
            .action(
                crate::primitives::action_button(
                    "marketplace-skills-empty-install",
                    "Install from file…",
                    true,
                    cx.listener(|this, _, _, cx| this.choose_skill_source(false, cx)),
                )
                .debug_selector(|| "marketplace-skills-empty-install".into()),
            )
            .action(
                crate::primitives::action_button(
                    "marketplace-skills-empty-settings",
                    "Open Skills settings",
                    false,
                    cx.listener(|this, _, _, cx| {
                        this.connectors_open_section(Section::Skills, cx)
                    }),
                )
                .debug_selector(|| "marketplace-skills-open-settings".into()),
            )
        };
        div()
            .id("marketplace-skills-empty")
            .debug_selector(|| "marketplace-skills-empty".into())
            .role(gpui::Role::Status)
            .flex()
            .flex_col()
            .items_center()
            .rounded_xl()
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.02))
            .py_4()
            .child(empty.build())
            .into_any_element()
    }

    pub(crate) fn skills_clear_filters(&mut self, cx: &mut Context<Self>) {
        self.skills.category.clear();
        self.skills.query.clear();
        self.skills_page = SEARCH_RESULT_LIMIT;
        if let Some(input) = self.fields.get("skills-filter") {
            input.update(cx, |input, cx| input.set_text(String::new(), cx));
        }
        cx.notify();
    }

    fn skills_index(&mut self) -> Rc<SkillsIndex> {
        let revision = self.skills.revision;
        let len = self.skills.items.len();
        if let Some(index) = &self.skills_index
            && index.revision == revision
            && index.len == len
        {
            return index.clone();
        }
        let haystacks = self
            .skills
            .items
            .iter()
            .map(|skill| {
                let mut haystack = format!(
                    "{} {} {} {} {} {} {}",
                    skill.name,
                    skill.description,
                    skill.provider,
                    skill.scope,
                    skill.collection,
                    skill.path,
                    skill.version.as_deref().unwrap_or("")
                );
                if let Some(author) = skill.author.as_deref() {
                    haystack.push(' ');
                    haystack.push_str(author);
                }
                if let Some(source) = skill.source.as_deref() {
                    haystack.push(' ');
                    haystack.push_str(source);
                }
                for tag in &skill.tags {
                    haystack.push(' ');
                    haystack.push_str(tag);
                }
                haystack.to_lowercase()
            })
            .collect();
        let index = Rc::new(SkillsIndex {
            revision,
            len,
            haystacks,
        });
        self.skills_index = Some(index.clone());
        index
    }

    /// Skills catalog derivations shared by every render with the same inputs.
    pub(super) fn skills_derived(&mut self) -> Rc<SkillsDerived> {
        let revision = self.skills.revision;
        let len = self.skills.items.len();
        let query = normalize_query(&self.skills.query);
        let category = normalize_collection(&self.skills.category);
        let sort = self.skills.sort;
        let page = self.skills_page.max(SEARCH_RESULT_LIMIT);
        if let Some(cached) = &self.skills_derived
            && cached.revision == revision
            && cached.len == len
            && cached.query == query
            && cached.category == category
            && cached.sort == sort
            && cached.page == page
        {
            return cached.clone();
        }
        let has_query = !query.is_empty();
        let index = has_query.then(|| self.skills_index());
        let scope: Vec<&CatalogSkill> = if let Some(index) = &index {
            self.skills
                .items
                .iter()
                .enumerate()
                .filter(|(ix, _)| index.haystacks[*ix].contains(&query))
                .map(|(_, skill)| skill)
                .collect()
        } else {
            self.skills.items.iter().collect()
        };
        let mut tally = vec![0usize; SKILL_COLLECTIONS.len()];
        for skill in &scope {
            if let Some(pos) = SKILL_COLLECTIONS
                .iter()
                .position(|(id, _)| *id == skill.collection)
                && pos > 0
            {
                tally[pos] += 1;
            }
        }
        tally[0] = scope.len();
        let counts = SKILL_COLLECTIONS
            .iter()
            .enumerate()
            .map(|(ix, (id, label))| (*id, *label, tally[ix]))
            .collect();
        let mut filtered: Vec<&CatalogSkill> = scope
            .into_iter()
            .filter(|skill| category == "all" || skill.collection == category)
            .collect();
        sort_skill_refs(&mut filtered, sort);
        let filtered_count = filtered.len();
        let total = self.skills.items.len();
        let installed = self
            .skills
            .items
            .iter()
            .filter(|skill| skill.installed())
            .count();
        let mut remaining = 0;
        let visible_filtered_count;
        let sections: Vec<SkillSection> = if has_query {
            visible_filtered_count = filtered_count.min(SEARCH_RESULT_LIMIT);
            if filtered.is_empty() {
                Vec::new()
            } else {
                let skills: Vec<CatalogSkill> = filtered
                    .iter()
                    .take(SEARCH_RESULT_LIMIT)
                    .map(|skill| (*skill).clone())
                    .collect();
                let total = skills.len();
                vec![SkillSection {
                    id: "search".into(),
                    label: "Results".into(),
                    total,
                    skills,
                }]
            }
        } else if category != "all" {
            let visible: Vec<CatalogSkill> = filtered.iter().take(page).copied().cloned().collect();
            visible_filtered_count = visible.len();
            remaining = filtered_count.saturating_sub(visible.len());
            if filtered.is_empty() {
                Vec::new()
            } else {
                vec![SkillSection {
                    id: category.clone(),
                    label: catalog::collection_label(&category).to_owned(),
                    total: filtered_count,
                    skills: visible,
                }]
            }
        } else {
            visible_filtered_count = filtered_count;
            let mut sections: Vec<SkillSection> = Vec::new();
            for (id, label) in SKILL_COLLECTIONS.iter().skip(1) {
                let matched: Vec<&CatalogSkill> = filtered
                    .iter()
                    .copied()
                    .filter(|skill| skill.collection == *id)
                    .collect();
                if matched.is_empty() {
                    continue;
                }
                let total = matched.len();
                let skills = matched
                    .into_iter()
                    .take(SECTION_PREVIEW_LIMIT)
                    .cloned()
                    .collect();
                sections.push(SkillSection {
                    id: (*id).to_owned(),
                    label: (*label).to_owned(),
                    total,
                    skills,
                });
            }
            let mut others: Vec<String> = Vec::new();
            for skill in &filtered {
                if !SKILL_COLLECTIONS
                    .iter()
                    .any(|(id, _)| *id == skill.collection)
                    && !others.contains(&skill.collection)
                {
                    others.push(skill.collection.clone());
                }
            }
            for collection in others {
                let matched: Vec<&CatalogSkill> = filtered
                    .iter()
                    .copied()
                    .filter(|skill| skill.collection == collection)
                    .collect();
                let total = matched.len();
                let skills = matched
                    .into_iter()
                    .take(SECTION_PREVIEW_LIMIT)
                    .cloned()
                    .collect();
                sections.push(SkillSection {
                    id: collection.clone(),
                    label: collection,
                    total,
                    skills,
                });
            }
            sections
        };
        self.skills_builds += 1;
        let derived = Rc::new(SkillsDerived {
            revision,
            len,
            query,
            category,
            sort,
            page,
            counts,
            total,
            installed,
            filtered_count,
            visible_filtered_count,
            sections,
            has_query,
            active_category: normalize_collection(&self.skills.category),
            remaining,
        });
        self.skills_derived = Some(derived.clone());
        derived
    }

    fn skill_import_panel(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.skills.import_loading
            && self.skills.import_preview.is_none()
            && self.skills.import_error.is_none()
        {
            return None;
        }
        let preview_ready = self.skills.preview_ready();
        let apply_label = self
            .skills
            .import_preview
            .as_ref()
            .map(|preview| {
                let pending: Vec<_> = preview
                    .candidates
                    .iter()
                    .filter(|candidate| !matches!(candidate.action, InstallAction::Unchanged))
                    .collect();
                if pending.len() == 1 {
                    match pending[0].action {
                        InstallAction::Install => "Install".to_owned(),
                        InstallAction::Update { .. } => "Update".to_owned(),
                        InstallAction::Unchanged => "Install".to_owned(),
                    }
                } else if pending.is_empty() {
                    "Up to date".to_owned()
                } else {
                    format!("Install {} skills", pending.len())
                }
            })
            .unwrap_or_else(|| "Install".into());
        let can_dismiss =
            preview_ready || self.skills.import_error.is_some() || self.skills.import_loading;
        let busy = self.skills.busy.is_some();
        let mut panel = div()
            .id("marketplace-skill-import")
            .debug_selector(|| "marketplace-skill-import".into())
            .mb_4()
            .rounded_xl()
            .border_1()
            .border_color(content(0.12))
            .bg(content(0.025))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child("Review before installing"),
                    )
                    .when(can_dismiss, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    secondary_button(
                                        "marketplace-skill-import-cancel",
                                        "Cancel",
                                        false,
                                        false,
                                    )
                                    .debug_selector(|| "marketplace-skill-import-cancel".into())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.dismiss_skill_import(cx)),
                                    ),
                                )
                                .when(preview_ready, |d| {
                                    d.child(
                                        primary_button(
                                            "marketplace-skill-import-apply",
                                            apply_label,
                                            busy,
                                        )
                                        .debug_selector(|| "marketplace-skill-import-apply".into())
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.apply_skill_import(cx)
                                            }),
                                        ),
                                    )
                                }),
                        )
                    }),
            );
        if self.skills.import_loading {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(12.))
                    .text_color(content(0.68))
                    .child(spinner_icon(
                        "marketplace-skill-import-spin",
                        content(0.6),
                        13.,
                    ))
                    .child("Reading the skill source…"),
            );
        }
        if let Some(error) = self.skills.import_error.clone() {
            panel = panel.child(
                div()
                    .id("marketplace-skill-import-error")
                    .debug_selector(|| "marketplace-skill-import-error".into())
                    .role(gpui::Role::Alert)
                    .rounded_lg()
                    .border_1()
                    .border_color(status_fail().opacity(0.3))
                    .bg(status_fail().opacity(0.08))
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(status_fail())
                    .child(error),
            );
        }
        if let Some(preview) = self.skills.import_preview.clone() {
            panel = panel.child(
                div()
                    .debug_selector(|| "marketplace-skill-import-source".into())
                    .truncate()
                    .text_size(px(11.))
                    .line_height(px(15.))
                    .text_color(content(0.66))
                    .child(preview.source.display().to_string()),
            );
            let rows: Vec<AnyElement> = preview
                .candidates
                .iter()
                .map(|candidate| {
                    let action_label = candidate.action.label();
                    let action_tint = match candidate.action {
                        InstallAction::Install => ok_ink(),
                        InstallAction::Update { .. } => status_warn(),
                        InstallAction::Unchanged => content(0.6),
                    };
                    let mut row = div()
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.07))
                        .bg(content(0.02))
                        .px_3()
                        .py_2p5()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .min_w_0()
                                        .flex()
                                        .items_baseline()
                                        .gap_2()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(12.5))
                                                .line_height(px(17.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(content(0.95))
                                                .child(candidate.definition.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(px(10.5))
                                                .text_color(content(0.64))
                                                .child(format!(
                                                    "v{} · {}",
                                                    candidate.definition.version,
                                                    candidate.definition.entry
                                                )),
                                        ),
                                )
                                .child(status_badge(action_label, action_tint, true)),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .text_color(content(0.68))
                                .child(candidate.definition.description.clone()),
                        );
                    for warning in &candidate.warnings {
                        row = row.child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(15.))
                                .text_color(status_warn())
                                .child(warning.clone()),
                        );
                    }
                    row.into_any_element()
                })
                .collect();
            panel = panel.child(div().flex().flex_col().gap_2().children(rows));
            if let Some(first) = preview.candidates.first() {
                panel = panel.child(
                    div()
                        .id("marketplace-skill-import-instructions-scroll")
                        .debug_selector(|| "marketplace-skill-import-instructions".into())
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.015))
                        .p_3()
                        .font_family(crate::fonts::mono())
                        .text_size(px(11.5))
                        .line_height(px(17.))
                        .text_color(content(0.72))
                        .child(first.definition.instructions.clone()),
                );
            }
            for warning in &preview.warnings {
                panel = panel.child(
                    div()
                        .text_size(px(11.))
                        .text_color(status_warn())
                        .child(warning.clone()),
                );
            }
        }
        Some(panel.into_any_element())
    }

    fn skill_detail(&mut self, skill: CatalogSkill, cx: &mut Context<Self>) -> AnyElement {
        let id = skill.id.clone();
        let name = skill.name.clone();
        let enabled = skill.enabled;
        let busy = self.skills.busy.is_some();
        let crumbs = vec![
            "Skills".to_owned(),
            crate::marketplace::catalog_collection_label(&skill.collection).to_owned(),
            name.clone(),
        ];
        if skill.instructions.is_some()
            && self
                .skill_doc
                .as_ref()
                .is_none_or(|(doc_id, _)| doc_id != &id)
            && let Some(text) = skill.instructions.clone()
        {
            self.ensure_skill_document(&id, text, cx);
        }
        let doc = self
            .skill_doc
            .as_ref()
            .filter(|(doc_id, _)| doc_id == &id)
            .map(|(_, doc)| doc.clone());
        let primary_selector = "marketplace-detail-primary".to_owned();
        let primary_label = if enabled {
            "Disable for agents"
        } else {
            "Enable for agents"
        };
        let primary = primary_button_with_leading(
            "marketplace-skill-primary",
            primary_label,
            icon(if enabled { "x" } else { "check" }, 13.),
            busy,
        )
        .debug_selector(move || primary_selector.clone());
        let primary = if busy {
            primary.opacity(0.4)
        } else {
            activate_on_key(primary, cx, {
                let id = id.clone();
                move |this, cx| this.toggle_skill(&id, cx)
            })
        };
        let mut actions: Vec<AnyElement> = vec![primary.into_any_element()];
        if skill.installed() && self.skills.confirm_uninstall.as_deref() != Some(name.as_str()) {
            let uninstall =
                secondary_button("marketplace-skill-uninstall", "Uninstall…", true, busy)
                    .debug_selector(|| "marketplace-skill-uninstall".into());
            let uninstall = if busy {
                uninstall.opacity(0.4)
            } else {
                activate_on_key(uninstall, cx, {
                    let name = name.clone();
                    move |this, cx| {
                        this.skills.confirm_uninstall = Some(name.clone());
                        cx.notify();
                    }
                })
            };
            actions.push(uninstall.into_any_element());
        }
        let reveal = secondary_button_with_leading(
            "marketplace-skill-reveal",
            "Show in folder",
            icon("folder-open", 13.),
            false,
            false,
        )
        .debug_selector(|| "marketplace-skill-reveal".into())
        .on_click(cx.listener({
            let path = skill.path.clone();
            move |_, _, _, cx| cx.reveal_path(Path::new(&path))
        }));
        actions.push(reveal.into_any_element());
        let settings = secondary_button(
            "marketplace-skill-settings",
            "Skills settings",
            false,
            false,
        )
        .debug_selector(|| "marketplace-skill-settings".into());
        let settings = activate_on_key(settings, cx, |this, cx| {
            this.connectors_open_section(Section::Skills, cx)
        });
        actions.push(settings.into_any_element());

        let meta = if skill.installed() {
            match skill.version.as_deref() {
                Some(version) => format!("Version {version}"),
                None => "Installed".to_owned(),
            }
        } else {
            format!(
                "{} · {}",
                crate::marketplace::catalog_collection_label(&skill.collection),
                skill.provider
            )
        };
        let status = if enabled {
            status_badge("Enabled", ok_ink(), true)
        } else {
            status_badge("Disabled", content(0.66), false)
        };

        let mut body: Vec<AnyElement> = Vec::new();
        body.push(self.detail_back(&crumbs, cx));
        body.push(
            div()
                .flex()
                .flex_wrap()
                .items_start()
                .gap_5()
                .pt_5()
                .pb_5()
                .child(Self::skill_glyph(&skill, 64.))
                .child(
                    div()
                        .min_w(px(240.))
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .debug_selector(|| "marketplace-detail-title".into())
                                        .text_size(px(26.))
                                        .line_height(px(32.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(content(1.))
                                        .child(name.clone()),
                                )
                                .child(status),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .line_height(px(17.))
                                .text_color(content(0.66))
                                .child(meta),
                        )
                        .child(
                            div()
                                .max_w(px(640.))
                                .text_size(px(14.))
                                .line_height(px(21.))
                                .text_color(content(0.71))
                                .child(skill.description.clone()),
                        )
                        .child(
                            div()
                                .pt_2()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .children(actions),
                        ),
                )
                .into_any_element(),
        );
        if !skill.tags.is_empty() {
            body.push(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1p5()
                    .pb_5()
                    .children(skill.tags.iter().map(|tag| {
                        div()
                            .h(px(24.))
                            .px_2p5()
                            .rounded_full()
                            .border_1()
                            .border_color(content(0.09))
                            .bg(content(0.03))
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .text_color(content(0.66))
                            .child(tag.clone())
                            .into_any_element()
                    }))
                    .into_any_element(),
            );
        }
        if self.skills.confirm_uninstall.as_deref() == Some(name.as_str()) && skill.installed() {
            let confirm = div()
                .debug_selector(|| "marketplace-skill-uninstall-confirm-box".into())
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(status_fail().opacity(0.35))
                .bg(status_fail().opacity(0.07))
                .px_3()
                .py_2()
                .mb_5()
                .child(
                    div()
                        .min_w(px(200.))
                        .flex_1()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(content(0.8))
                        .child(format!(
                            "Remove {name} from your installed skills? Its library files are deleted; project and personal copies stay untouched."
                        )),
                )
                .child(
                    secondary_button("marketplace-skill-uninstall-cancel", "Cancel", false, false)
                        .debug_selector(|| "marketplace-skill-uninstall-cancel".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.skills.confirm_uninstall = None;
                            cx.notify();
                        })),
                )
                .child(
                    secondary_button("marketplace-skill-uninstall-confirm", "Remove", true, busy)
                        .debug_selector(|| "marketplace-skill-uninstall-confirm".into())
                        .on_click(cx.listener({
                            let name = name.clone();
                            move |this, _, _, cx| this.uninstall_skill(name.clone(), cx)
                        })),
                );
            body.push(confirm.into_any_element());
        }
        let doc_lines = skill
            .instructions
            .as_deref()
            .map(|text| text.lines().count())
            .or_else(|| {
                self.skills
                    .detail_text
                    .as_ref()
                    .and_then(|(cached_id, result)| {
                        (cached_id == &id)
                            .then(|| result.as_ref().ok().map(|text| text.lines().count()))
                            .flatten()
                    })
            })
            .unwrap_or(8)
            .max(4);
        let doc_height = (doc_lines as f32 * 22. + 64.).clamp(140., 360.);
        // Instructions document.
        let mut instr = div()
            .debug_selector(|| "marketplace-skill-instructions-section".into())
            .flex()
            .flex_col()
            .gap_2()
            .mb_6()
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.9))
                    .child("Instructions"),
            );
        let pane = match doc {
            Some(doc) => div()
                .debug_selector(|| "marketplace-skill-document-pane".into())
                .h(px(doc_height))
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .rounded_xl()
                .border_1()
                .border_color(content(0.09))
                .bg(content(0.015))
                .child(doc)
                .into_any_element(),
            None => {
                let cached_error = self
                    .skills
                    .detail_text
                    .as_ref()
                    .and_then(|(id_cached, result)| (id_cached == &id).then(|| result.clone()));
                match cached_error {
                    Some(Err(error)) => div()
                        .id("marketplace-skill-document-error")
                        .debug_selector(|| "marketplace-skill-document-error".into())
                        .role(gpui::Role::Alert)
                        .rounded_lg()
                        .border_1()
                        .border_color(status_fail().opacity(0.3))
                        .bg(status_fail().opacity(0.08))
                        .px_3()
                        .py_2()
                        .text_size(px(12.))
                        .text_color(status_fail())
                        .child(error)
                        .into_any_element(),
                    _ => div()
                        .id("marketplace-skill-document-loading")
                        .debug_selector(|| "marketplace-skill-document-loading".into())
                        .role(gpui::Role::Status)
                        .h(px(160.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.08))
                        .bg(content(0.015))
                        .text_size(px(12.))
                        .text_color(content(0.68))
                        .child(spinner_icon(
                            "marketplace-skill-doc-spin",
                            content(0.6),
                            13.,
                        ))
                        .child("Loading instructions…")
                        .into_any_element(),
                }
            }
        };
        instr = instr.child(pane);
        body.push(instr.into_any_element());

        // Resources.
        if !skill.resources.is_empty() {
            let rows: Vec<AnyElement> = skill
                .resources
                .iter()
                .map(|resource| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .px_4()
                        .py_2p5()
                        .border_t_1()
                        .border_color(content(0.05))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(crate::fonts::mono())
                                .text_size(px(11.5))
                                .text_color(content(0.74))
                                .child(resource.path.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(content(0.64))
                                .child(format!("{} bytes", resource.content.len())),
                        )
                        .into_any_element()
                })
                .collect();
            body.push(
                div()
                    .debug_selector(|| "marketplace-skill-resources".into())
                    .mb_6()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.9))
                            .child(format!("Resources ({})", skill.resources.len())),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .rounded_xl()
                            .border_1()
                            .border_color(content(0.09))
                            .bg(content(0.02))
                            .children(rows),
                    )
                    .into_any_element(),
            );
        }

        // Details table.
        let mut rows: Vec<AnyElement> = Vec::new();
        let detail_rows = [
            (
                "Collection",
                crate::marketplace::catalog_collection_label(&skill.collection).to_owned(),
            ),
            ("Source", skill.provider.clone()),
            ("Scope", skill.scope.clone()),
            ("Path", skill.path.clone()),
        ];
        for (label, value) in detail_rows {
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_4()
                    .px_4()
                    .py_2p5()
                    .border_t_1()
                    .border_color(content(0.05))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(96.))
                            .text_size(px(11.5))
                            .text_color(content(0.64))
                            .child(label),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_right()
                            .when(label == "Path", |d| {
                                d.font_family(crate::fonts::mono()).text_size(px(11.))
                            })
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.74))
                            .child(value),
                    )
                    .into_any_element(),
            );
        }
        if let Some(author) = skill.author.clone() {
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_4()
                    .px_4()
                    .py_2p5()
                    .border_t_1()
                    .border_color(content(0.05))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(96.))
                            .text_size(px(11.5))
                            .text_color(content(0.64))
                            .child("Author"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_right()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.74))
                            .child(author),
                    )
                    .into_any_element(),
            );
        }
        if let Some(source) = skill.source.clone() {
            rows.push(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_4()
                    .px_4()
                    .py_2p5()
                    .border_t_1()
                    .border_color(content(0.05))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(96.))
                            .text_size(px(11.5))
                            .text_color(content(0.64))
                            .child("Origin"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_right()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.74))
                            .child(source),
                    )
                    .into_any_element(),
            );
        }
        body.push(
            div()
                .debug_selector(|| "marketplace-skill-details-meta".into())
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.9))
                        .child("Details"),
                )
                .child(
                    div()
                        .overflow_hidden()
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.09))
                        .bg(content(0.02))
                        .children(rows),
                )
                .into_any_element(),
        );
        div()
            .id("marketplace-detail-skill")
            .debug_selector(|| "marketplace-detail".into())
            .role(Role::Region)
            .aria_label("Skill details")
            .flex()
            .flex_col()
            .min_w_0()
            .children(body)
            .into_any_element()
    }

    pub(crate) fn skills_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let initial_loading =
            self.skills.loading && !self.skills.loaded && self.skills.items.is_empty();
        let busy = self.skills.busy.is_some();
        let derived = self.skills_derived();
        let has_query = derived.has_query;
        let active_category = derived.active_category.clone();
        let total = derived.total;
        let installed = derived.installed;
        let filtered_count = derived.filtered_count;
        let visible_filtered_count = derived.visible_filtered_count;
        let counts = &derived.counts;
        let sections = &derived.sections;
        let remaining = derived.remaining;

        let detail_skill = match &self.detail {
            Some(MarketplaceDetail::Skill(id)) => self
                .skills
                .items
                .iter()
                .find(|skill| &skill.id == id)
                .cloned(),
            _ => None,
        };

        let mut section: Vec<AnyElement> = Vec::new();
        // Header row: summary + install/settings actions.
        let summary = if self.skills.loaded {
            format!(
                "{installed} installed · {} discovered",
                total.saturating_sub(installed)
            )
        } else if initial_loading {
            "Loading skills…".to_owned()
        } else {
            "Ready to install".to_owned()
        };
        let install_file = primary_button_with_leading(
            "marketplace-skills-install-file",
            "Install from file…",
            icon("plus", 13.).text_color(primary_ink()),
            busy,
        )
        .debug_selector(|| "marketplace-skills-install-file".into());
        let install_file = if busy {
            install_file.opacity(0.4)
        } else {
            activate_on_key(install_file, cx, |this, cx| {
                this.choose_skill_source(false, cx)
            })
        };
        let install_folder = secondary_button_with_leading(
            "marketplace-skills-install-folder",
            "From folder…",
            icon("folder-add", 13.),
            false,
            busy,
        )
        .debug_selector(|| "marketplace-skills-install-folder".into());
        let install_folder = if busy {
            install_folder.opacity(0.4)
        } else {
            activate_on_key(install_folder, cx, |this, cx| {
                this.choose_skill_source(true, cx)
            })
        };
        let settings = secondary_button(
            "marketplace-skills-settings",
            "Skills settings",
            false,
            false,
        )
        .debug_selector(|| "marketplace-skills-settings".into());
        let settings = activate_on_key(settings, cx, |this, cx| {
            this.connectors_open_section(Section::Skills, cx)
        });
        if let Some(banner) = self.skill_notice_banner() {
            section.push(banner);
        }
        if let Some(banner) = self.skill_busy_banner() {
            section.push(banner);
        }
        if let Some(banner) = self.skill_error_banner(cx) {
            section.push(banner);
        }
        if detail_skill.is_none() {
            if let Some(panel) = self.skill_import_panel(cx) {
                section.push(panel);
            }
            let toolbar = div()
                .debug_selector(|| "marketplace-skills-toolbar".into())
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .w_full()
                .pb_1()
                .child(self.skill_search_bar(cx))
                .child(self.skill_sort_button(cx))
                .child(install_folder)
                .child(install_file)
                .child(settings)
                .into_any_element();
            section.push(toolbar);
            if initial_loading {
                let cols = self.grid_columns();
                section.push(self.skill_loading_skeleton(cols));
            } else {
                if self.skills.loading && !self.skills.items.is_empty() {
                    section.push(
                        div()
                            .id("marketplace-skills-refreshing")
                            .debug_selector(|| "marketplace-skills-refreshing".into())
                            .role(gpui::Role::Status)
                            .pb_3()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.66))
                            .child(spinner_icon(
                                "marketplace-skills-refresh-spin",
                                content(0.64),
                                13.,
                            ))
                            .child("Refreshing skills…")
                            .into_any_element(),
                    );
                }
                let show_chips = !counts.is_empty()
                    && (!has_query
                        || counts
                            .iter()
                            .filter(|(id, _, count)| *id != "all" && *count > 0)
                            .count()
                            > 1);
                let mut meta_row: Vec<AnyElement> = vec![
                    div()
                        .debug_selector(|| "marketplace-skills-count".into())
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(content(0.66))
                        .child(summary)
                        .into_any_element(),
                ];
                if show_chips {
                    for &(id, label, count) in counts.iter() {
                        if count == 0 {
                            continue;
                        }
                        let selected = active_category == id;
                        let chip = div()
                            .id(SharedString::from(format!("skills-chip-{id}")))
                            .debug_selector(move || format!("marketplace-skills-category-{id}"))
                            .role(gpui::Role::Button)
                            .aria_label(format!("Filter skills by {label}: {count} skills"))
                            .aria_selected(selected)
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .h(px(28.))
                            .px(px(10.))
                            .rounded_full()
                            .border_1()
                            .border_color(if selected {
                                content(0.0)
                            } else {
                                content(0.09)
                            })
                            .when(selected, |d| {
                                d.bg(content(0.92)).text_color(background_base())
                            })
                            .when(!selected, |d| {
                                d.bg(content(0.02))
                                    .text_color(content(0.65))
                                    .hover(|s| s.bg(content(0.07)).text_color(content(1.)))
                            })
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(label)
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(if selected {
                                        background_base().opacity(0.65)
                                    } else {
                                        content(0.62)
                                    })
                                    .child(count.to_string()),
                            );
                        let id_owned = id.to_owned();
                        let chip = activate_on_key(chip, cx, move |this, cx| {
                            this.skills.category = id_owned.clone();
                            this.skills_page = SEARCH_RESULT_LIMIT;
                            cx.notify();
                        })
                        .when(selected, |d| {
                            d.focus(|s| s.bg(content(0.82)).border_color(accent_color()))
                        });
                        meta_row.push(chip.into_any_element());
                    }
                }
                if has_query || active_category != "all" {
                    let clear_inline = secondary_button(
                        "marketplace-skills-clear-filters-inline",
                        "Clear filters",
                        false,
                        false,
                    )
                    .debug_selector(|| "marketplace-skills-clear-filters-inline".into());
                    let clear_inline =
                        activate_on_key(clear_inline, cx, |this, cx| this.skills_clear_filters(cx));
                    let summary_text = if has_query {
                        format!(
                            "Showing {} of {} matching skills",
                            visible_filtered_count, filtered_count
                        )
                    } else {
                        format!(
                            "Showing {} of {} {} skills",
                            visible_filtered_count,
                            total,
                            crate::marketplace::catalog_collection_label(&active_category)
                        )
                    };
                    meta_row.push(
                        div()
                            .id("marketplace-skills-summary")
                            .debug_selector(|| "marketplace-skills-summary".into())
                            .role(gpui::Role::Status)
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(content(0.66))
                            .child(summary_text)
                            .child(clear_inline)
                            .into_any_element(),
                    );
                }
                section.push(
                    div()
                        .debug_selector(|| "marketplace-skills-chips".into())
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .pb_1()
                        .children(meta_row)
                        .into_any_element(),
                );
                if sections.is_empty() {
                    section.push(self.skill_empty_state(cx));
                } else {
                    let cols = self.grid_columns();
                    let mut section_els: Vec<AnyElement> = Vec::new();
                    for section in sections {
                        let section_id = section.id.clone();
                        let label = section.label.clone();
                        let total_in_section = section.total;
                        let visible = &section.skills;
                        let is_active = active_category == section_id;
                        let see_all = if has_query {
                            None
                        } else {
                            let see_all_label = if is_active {
                                "‹ All skills"
                            } else {
                                "See all ›"
                            };
                            let see_all_id = section_id.clone();
                            let see_all = div()
                                .id(SharedString::from(format!("skills-see-all-{section_id}")))
                                .debug_selector(move || {
                                    format!("marketplace-skills-see-all-{see_all_id}")
                                })
                                .role(gpui::Role::Button)
                                .aria_label(if is_active {
                                    format!("Show every skill collection instead of {label}")
                                } else {
                                    format!("Show all {label} skills")
                                })
                                .flex()
                                .items_center()
                                .h(px(26.))
                                .px_2()
                                .rounded_md()
                                .border_1()
                                .border_color(content(0.0))
                                .text_size(px(11.5))
                                .line_height(px(16.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(content(0.74))
                                .hover(|s| s.bg(content(0.06)).text_color(content(1.)))
                                .child(see_all_label);
                            let next_category = if is_active {
                                "all".to_owned()
                            } else {
                                section_id.clone()
                            };
                            Some(activate_on_key(see_all, cx, move |this, cx| {
                                this.skills.category = next_category.clone();
                                this.skills_page = SEARCH_RESULT_LIMIT;
                                cx.notify();
                            }))
                        };
                        let header = div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_baseline()
                                    .gap_2()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(14.))
                                            .line_height(px(20.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(content(0.95))
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .debug_selector({
                                                let section_id = section_id.clone();
                                                move || {
                                                    format!("marketplace-skills-count-{section_id}")
                                                }
                                            })
                                            .text_size(px(12.))
                                            .line_height(px(16.))
                                            .text_color(content(0.64))
                                            .child(total_in_section.to_string()),
                                    ),
                            )
                            .when_some(see_all, |d, see_all| d.child(see_all));
                        // A short section uses the available columns; a single
                        // card never stretches across the whole row.
                        let grid_cols = if visible.len() == 1 { 1 } else { cols };
                        let cards: Vec<AnyElement> = visible
                            .iter()
                            .map(|skill| self.skill_card(skill, cx))
                            .collect();
                        let rows = card_rows(cards, usize::from(grid_cols));
                        let grid_id = section_id.clone();
                        section_els.push(
                            div()
                                .debug_selector(move || {
                                    format!("marketplace-skills-section-{section_id}")
                                })
                                .flex()
                                .flex_col()
                                .gap_3()
                                .child(header)
                                .child(
                                    div()
                                        .debug_selector(move || {
                                            format!("marketplace-skills-grid-{grid_id}")
                                        })
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .children(rows),
                                )
                                .into_any_element(),
                        );
                    }
                    if !section_els.is_empty() {
                        section.push(
                            div()
                                .flex()
                                .flex_col()
                                .gap_7()
                                .children(section_els)
                                .into_any_element(),
                        );
                    }
                }
                if remaining > 0 {
                    let amount = remaining.min(SEARCH_RESULT_LIMIT);
                    let label = format!("Show {amount} more");
                    let more =
                        secondary_button("marketplace-skills-show-more", label, false, false)
                            .debug_selector(|| "marketplace-skills-show-more".into());
                    let more = activate_on_key(more, cx, |this, cx| {
                        this.skills_page = this.skills_page.saturating_add(SEARCH_RESULT_LIMIT);
                        cx.notify();
                    });
                    section.push(
                        div()
                            .debug_selector(|| "marketplace-skills-more".into())
                            .flex()
                            .justify_center()
                            .child(more)
                            .into_any_element(),
                    );
                }
            }
        } else if let Some(skill) = detail_skill {
            section.push(self.skill_detail(skill, cx));
        }
        div()
            .debug_selector(|| "marketplace-skills-section".into())
            .flex()
            .flex_col()
            .child(div().flex().flex_col().gap_3().pt_1().children(section))
            .into_any_element()
    }
}

impl SkillsState {
    fn preview_ready(&self) -> bool {
        self.import_preview.is_some()
    }
}
