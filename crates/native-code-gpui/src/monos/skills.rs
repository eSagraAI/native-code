//! Installed-skills controls in the Bot profile and its inline settings.
//! The heavy lifting (validation, storage, versioning) stays in
//! `native_code_core::skills::library`; this module only toggles per-Bot
//! assignment and opens the same preview/install flow as Settings.
use super::*;
use gpui::{AnyElement, FontWeight};

fn library_toggle(
    id: String,
    label: String,
    on: bool,
    disabled: bool,
    cx: &mut Context<Monos>,
    change: impl Fn(&mut Monos, bool, &mut Context<Monos>) + 'static,
) -> AnyElement {
    let selector = format!("skill-switch-{id}");
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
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

fn skills_label() -> AnyElement {
    div()
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.4))
        .child("Skills")
        .into_any_element()
}

impl Monos {
    pub(super) fn skills_library_root(&self) -> PathBuf {
        native_code_core::mono::template::skills_root_for(&self.root)
    }

    /// Re-reads installed skill metadata synchronously (one small index file)
    /// for the lightweight profile/settings panels. Settings has its own
    /// background-loaded state.
    pub(super) fn refresh_skill_library(&mut self) {
        match crate::runtime::locked(&self.store)
            .map_err(|error| error.to_string())
            .and_then(|db| {
                db.data_dir()
                    .map(native_code_core::skills::library::root_for_data)
                    .ok_or_else(|| "No app data folder for installed skills".to_string())
            })
            .and_then(|root| native_code_core::skills::library::list(&root))
        {
            Ok(items) => {
                self.skill_library = items;
                self.skill_library_error = None;
            }
            Err(error) => {
                self.skill_library_error = Some(error);
            }
        }
    }

    /// Enable/disable one installed skill for one Bot. Persisted in the
    /// roster and applied to the open chat immediately (picker + prompt).
    pub(super) fn set_bot_skill_enabled(
        &mut self,
        mono_id: &str,
        skill: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(mono) = self.roster.get_mut(mono_id) else {
            return;
        };
        mono.disabled_skills.retain(|name| name != skill);
        if !enabled {
            mono.disabled_skills.push(skill.to_string());
        }
        mono.normalize();
        self.configure_chat(mono_id, cx);
        self.save(cx);
        self.changed(cx);
    }

    pub(super) fn profile_skills(&self, mono: &Mono, cx: &mut Context<Self>) -> AnyElement {
        let mono_id = mono.id.clone();
        let name_label = mono.label();
        let mut rows = Vec::new();
        if let Some(error) = &self.skill_library_error {
            rows.push(
                div()
                    .debug_selector(|| "mono-profile-skills-error".into())
                    .text_size(px(11.))
                    .text_color(gpui::rgb(0xf87171))
                    .child(error.clone())
                    .into_any_element(),
            );
        } else if self.skill_library.is_empty() {
            rows.push(
                div()
                    .text_size(px(12.))
                    .text_color(content(0.45))
                    .child("No installed skills yet. Install one in Settings → Skills.")
                    .into_any_element(),
            );
        }
        for installed in &self.skill_library {
            let def = &installed.definition;
            let enabled = !mono.disabled_skills.iter().any(|name| name == &def.name);
            let target = mono_id.clone();
            let skill = def.name.clone();
            rows.push(
                div()
                    .debug_selector({
                        let skill = def.name.clone();
                        move || format!("mono-profile-skill-{}", skill)
                    })
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(content(if enabled { 0.85 } else { 0.45 }))
                                    .child(def.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(content(0.08))
                                    .px(px(5.))
                                    .py(px(1.))
                                    .text_size(px(9.5))
                                    .text_color(content(0.45))
                                    .child(format!("v{}", def.version)),
                            ),
                    )
                    .child(library_toggle(
                        format!("mono-profile-skill-toggle-{}", def.name),
                        format!("Enable {} for {}", def.name, name_label),
                        enabled,
                        false,
                        cx,
                        move |this, on, cx| {
                            this.set_bot_skill_enabled(&target, &skill, on, cx);
                        },
                    ))
                    .into_any_element(),
            );
        }
        let manage = crate::settings::widgets::secondary_button(
            "mono-profile-skills-manage",
            "Manage skills…",
            false,
            false,
        )
        .aria_label("Manage skills")
        .on_click(cx.listener(move |this, _, window, cx| {
            this.save_open_file(cx);
            this.profile = None;
            this.refresh_skill_library();
            this.settings = Some(super::panels::SettingsSection::Skills);
            window.focus(&this.settings_focus, cx);
            cx.notify();
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(skills_label())
            .children(rows)
            .child(manage)
            .into_any_element()
    }

    pub(super) fn skills_settings_page(&self, mono: &Mono, cx: &mut Context<Self>) -> AnyElement {
        let mono_id = mono.id.clone();
        let name_label = mono.label();
        let mut rows = Vec::new();
        if let Some(error) = &self.skill_library_error {
            rows.push(
                div()
                    .id("mono-settings-skills-error")
                    .debug_selector(|| "mono-settings-skills-error".into())
                    .role(Role::Alert)
                    .rounded_lg()
                    .border_1()
                    .border_color(gpui::rgb(0xf87171).opacity(0.3))
                    .px_3()
                    .py_2()
                    .text_size(px(12.))
                    .text_color(gpui::rgb(0xf87171))
                    .child(error.clone())
                    .into_any_element(),
            );
        } else if self.skill_library.is_empty() {
            rows.push(
                div()
                    .debug_selector(|| "mono-settings-skills-empty".into())
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.025))
                    .px_4()
                    .py_3()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.45))
                    .child("No installed skills yet. Install versioned skills from Settings → Skills, preview them, then enable them for this Bot here.")
                    .into_any_element(),
            );
        }
        let active = mono.disabled_skills.len();
        for installed in &self.skill_library {
            let def = &installed.definition;
            let enabled = !mono.disabled_skills.iter().any(|name| name == &def.name);
            let target = mono_id.clone();
            let skill = def.name.clone();
            let meta = [
                def.author.as_ref().map(|a| format!("by {a}")),
                def.source.as_ref().map(|s| format!("source {s}")),
                (!def.tags.is_empty()).then(|| def.tags.join(", ")),
                (!def.resources.is_empty()).then(|| {
                    format!(
                        "{} resource{} (never auto-executed)",
                        def.resources.len(),
                        if def.resources.len() == 1 { "" } else { "s" }
                    )
                }),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            rows.push(
                div()
                    .debug_selector({
                        let skill = def.name.clone();
                        move || format!("mono-settings-skill-{}", skill)
                    })
                    .flex()
                    .items_start()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .when(!enabled, |d| d.opacity(0.65))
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
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(content(0.95))
                                            .child(def.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(content(0.08))
                                            .px(px(6.))
                                            .py(px(1.))
                                            .text_size(px(10.))
                                            .text_color(content(0.55))
                                            .child(format!("v{}", def.version)),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(if enabled {
                                                accent_color().opacity(0.18)
                                            } else {
                                                content(0.08)
                                            })
                                            .px(px(6.))
                                            .py(px(1.))
                                            .text_size(px(10.))
                                            .text_color(if enabled {
                                                accent_color()
                                            } else {
                                                content(0.45)
                                            })
                                            .child(if enabled { "Enabled" } else { "Disabled" }),
                                    ),
                            )
                            .when(!def.description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .line_height(px(17.))
                                        .text_color(content(0.55))
                                        .child(def.description.clone()),
                                )
                            })
                            .when(!meta.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(content(0.38))
                                        .child(meta),
                                )
                            }),
                    )
                    .child(library_toggle(
                        format!("mono-settings-skill-toggle-{}", def.name),
                        format!("Enable {} for {}", def.name, name_label),
                        enabled,
                        false,
                        cx,
                        move |this, on, cx| {
                            this.set_bot_skill_enabled(&target, &skill, on, cx);
                        },
                    ))
                    .into_any_element(),
            );
        }
        div()
            .id("mono-skills-settings")
            .debug_selector(|| "mono-skills-settings".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_8()
            .pt_6()
            .pb_8()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Skills"),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(format!(
                                "{} disabled for this Bot · installed library only",
                                active
                            )),
                    ),
            )
            .child(
                div()
                    .pt_2()
                    .pb_4()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(content(0.45))
                    .child("Enabled skills are available to this Bot as /name; disabled skills are hidden from its picker and never expand in its prompts. Skills keep the app's normal permission rules and are never auto-executed."),
            )
            .child(
                div()
                    .overflow_hidden()
                    .rounded_xl()
                    .border_1()
                    .border_color(content(0.08))
                    .bg(content(0.025))
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .into_any_element()
    }
}
