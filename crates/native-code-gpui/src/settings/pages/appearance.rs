//! AppearancePage, ChatBackgroundCard, workspace themes and AccentColorPicker.
use crate::popover::{Align, Anchor, Side, popover};
use crate::settings::{
    CHAT_TEXT_SCALE_PERCENTS, Preferences, SettingsEvent, SettingsView, SliderKind,
    preferences::UI_SCALE_PERCENTS, widgets::secondary_button,
};
use crate::theme::*;
use gpui::{
    AnyElement, Context, Focusable, Role, SharedString, Window, div, linear_color_stop,
    linear_gradient, prelude::*, px, rgb,
};
use native_code_core::backdrop::BackdropKind;

/// ACCENT_COLOR_PRESETS, after the Default swatch.
pub(crate) const ACCENTS: [(u32, &str); 6] = [
    (0x4da3f5, "Blue"),
    (0x8b5cf6, "Violet"),
    (0xec4899, "Pink"),
    (0xef4444, "Red"),
    (0xf59e0b, "Orange"),
    (0x10b981, "Green"),
];

const EFFECTS: [(&str, &str); 6] = [
    ("none", "None"),
    ("dither", "Dither"),
    ("ascii", "ASCII"),
    ("halftone", "Halftone"),
    ("scanlines", "Scanlines"),
    ("gradient-blur", "Haze"),
];
fn effect_description(effect: &str) -> &'static str {
    match effect {
        "dither" => "Dithered palette",
        "ascii" => "Colored characters",
        "halftone" => "Print dots",
        "scanlines" => "Display lines",
        "gradient-blur" => "Soft fade",
        _ => "Original artwork",
    }
}

pub(crate) fn parse_hex(text: &str) -> Option<u32> {
    let hex = text.strip_prefix('#')?;
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

/// Preview the palette's neutral tones and accent at a menu icon's 16px.
pub(crate) fn swatch(surface: u32, panel: u32, solid: u32, accent: u32) -> AnyElement {
    div()
        .relative()
        .size_4()
        .overflow_hidden()
        .rounded(px(4.))
        .border_1()
        .border_color(content(0.15))
        .bg(rgb(surface))
        .child(
            div()
                .absolute()
                .top(px(2.))
                .bottom(px(2.))
                .left(px(4.))
                .right(px(-1.))
                .rounded_l(px(2.))
                .border_1()
                .border_color(rgb(solid))
                .bg(rgb(panel)),
        )
        .child(
            div()
                .absolute()
                .top(px(5.))
                .left(px(7.))
                .size(px(5.))
                .rounded_full()
                .bg(rgb(accent)),
        )
        .into_any_element()
}

impl SettingsView {
    pub(super) fn appearance_page(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.prefs.clone();
        let inset = !self.ctx.classic;
        let light = p.theme == "light"
            || (p.theme == "system"
                && matches!(
                    cx.window_appearance(),
                    gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
                ));
        let mut theme = vec![self.row(
            Some("theme"),
            true,
            "Theme",
            None,
            vec![self.segmented(
                "theme",
                "Theme",
                &p.theme,
                &[("system", "System"), ("dark", "Dark"), ("light", "Light")],
                cx,
                |this, v, cx| this.update(cx, |p| p.theme = v.into()),
            )],
        )];
        let options = crate::settings::palettes::PALETTES
            .iter()
            .map(|&(id, label, dark, pale)| {
                let palette = if light { pale } else { dark };
                (
                    id.to_owned(),
                    SharedString::from(label),
                    Some(swatch(
                        palette.surface,
                        palette.panel,
                        palette.solid,
                        palette.accent,
                    )),
                )
            })
            .collect();
        theme.push(self.row(
            Some("workspace-theme"),
            false,
            "Workspace theme",
            None,
            vec![self.select(
                "workspace-theme",
                "Workspace theme",
                &p.workspace_theme,
                options,
                Some(192.),
                cx,
                |this, v, cx| this.update(cx, |p| p.apply_workspace_theme(v)),
            )],
        ));
        #[cfg(target_os = "linux")]
        if cx.compositor_name() == "Wayland" {
            theme.push(self.toggle_row(
                "wayland-window-decorations",
                false,
                "Wayland window decorations",
                None,
                p.wayland_window_decorations,
                cx,
                |p, on| p.wayland_window_decorations = on,
            ));
        }
        let accent_picker = self.accent_picker(cx);
        theme.push(self.row(
            Some("accent-color"),
            false,
            "Accent color",
            None,
            vec![accent_picker],
        ));
        theme.push(self.row(
            Some("diff-colors"),
            false,
            "Diff colors",
            None,
            vec![self.segmented(
                "diff-colors",
                "Diff colors",
                &p.diff_palette,
                &[
                    ("default", "Default"),
                    ("colorblind", "Colorblind"),
                    ("high-contrast", "High contrast"),
                ],
                cx,
                |this, v, cx| this.update(cx, |p| p.diff_palette = v.into()),
            )],
        ));
        let mut page = vec![self.group(None, true, "Colors", None, None, theme)];
        let mut advanced = vec![
            self.row(
                Some("hue"),
                true,
                "Hue",
                None,
                vec![self.slider(SliderKind::Hue, format!("{}°", p.theme_hue), false, cx)],
            ),
            self.row(
                Some("saturation"),
                false,
                "Saturation",
                None,
                vec![self.slider(
                    SliderKind::Saturation,
                    format!("{}%", p.theme_saturation),
                    false,
                    cx,
                )],
            ),
            self.row(
                Some("dark-lightness"),
                false,
                "Dark-mode lightness",
                light.then(|| "Dark mode only.".into()),
                vec![self.slider(
                    SliderKind::DarkLightness,
                    format!("{}%", p.theme_dark_lightness),
                    light,
                    cx,
                )],
            ),
        ];
        let translucency = vec![
            self.row(
                Some("sidebar-opacity"),
                true,
                "Sidebar opacity",
                None,
                vec![self.slider(
                    SliderKind::SidebarOpacity,
                    format!("{}%", p.sidebar_opacity),
                    light,
                    cx,
                )],
            ),
            self.row(
                Some("main-pane-glass"),
                false,
                "Main pane glass",
                None,
                vec![self.toggle(
                    "main-pane-glass",
                    "Main pane glass",
                    p.body_glass,
                    light,
                    cx,
                    |this, on, cx| this.update(cx, |p| p.body_glass = on),
                )],
            ),
        ];
        page.push(self.group(
            None,
            false,
            "Translucency",
            if light {
                Some("Dark mode only.".into())
            } else {
                None
            },
            None,
            translucency,
        ));
        page.push(self.chat_background_card(cx));
        page.push(self.chat_backdrop_card(cx));
        let scale_options = UI_SCALE_PERCENTS
            .iter()
            .map(|percent| {
                (
                    percent.to_string(),
                    SharedString::from(format!("{percent}%")),
                    None,
                )
            })
            .collect();
        let mut layout = vec![
            self.row(
                Some("inset-layout"),
                true,
                "Layout",
                Some("Focused adds tabs and a right panel.".into()),
                vec![self.segmented(
                    "inset-layout",
                    "Layout",
                    if inset { "focused" } else { "classic" },
                    &[("classic", "Classic"), ("focused", "Focused")],
                    cx,
                    |_, value, cx| cx.emit(SettingsEvent::NewLayout(value == "focused")),
                )],
            ),
            self.row(
                Some("interface-scale"),
                false,
                "Interface scale",
                None,
                vec![self.select(
                    "interface-scale",
                    "Interface scale",
                    &p.ui_scale.to_string(),
                    scale_options,
                    None,
                    cx,
                    |this, v, cx| {
                        if let Ok(v) = v.parse() {
                            this.update(cx, |p| p.ui_scale = v)
                        }
                    },
                )],
            ),
            self.row(
                Some("chat-text-scale"),
                false,
                "Chat text size",
                None,
                vec![
                    self.select(
                        "chat-text-scale",
                        "Chat text size",
                        &Preferences::normalize_chat_text_scale(p.chat_text_scale).to_string(),
                        CHAT_TEXT_SCALE_PERCENTS
                            .iter()
                            .map(|percent| {
                                (
                                    percent.to_string(),
                                    SharedString::from(format!("{percent}%")),
                                    None,
                                )
                            })
                            .collect(),
                        None,
                        cx,
                        |this, v, cx| {
                            if let Ok(v) = v.parse() {
                                this.update(cx, |p| {
                                    p.chat_text_scale = Preferences::normalize_chat_text_scale(v)
                                })
                            }
                        },
                    ),
                ],
            ),
            self.toggle_row(
                "show-excluded-files",
                false,
                "Show excluded files",
                Some("Git-ignored files in Explorer."),
                p.show_excluded_files,
                cx,
                |p, on| p.show_excluded_files = on,
            ),
        ];
        if inset {
            layout.insert(
                1,
                self.row(
                    Some("new-layout-style"),
                    false,
                    "Workspace style",
                    None,
                    vec![self.segmented(
                        "new-layout-style",
                        "Workspace style",
                        if self.ctx.new_layout_boxy {
                            "boxy"
                        } else {
                            "rounded"
                        },
                        &[("rounded", "Rounded"), ("boxy", "Boxy")],
                        cx,
                        |_, value, cx| cx.emit(SettingsEvent::NewLayoutBoxy(value == "boxy")),
                    )],
                ),
            );
        }
        page.push(self.group(None, false, "Interface", None, None, layout));
        advanced.push(self.theme_file_row(cx));
        page.push(self.disclosure("appearance-advanced", "Advanced", None, advanced, cx));
        page
    }

    /// AccentColorPicker: Default plus six presets and a custom color.
    fn accent_picker(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let value = self.prefs.accent_color.clone();
        let preset = match &value {
            None => Some(0),
            Some(hex) => ACCENTS
                .iter()
                .position(|(c, _)| Some(*c) == parse_hex(hex))
                .map(|ix| ix + 1),
        };
        let custom = preset
            .is_none()
            .then(|| value.as_deref().and_then(parse_hex))
            .flatten();
        let weak = cx.weak_entity();
        let dot = |selected: bool, color: gpui::Hsla| {
            div()
                .size(px(14.))
                .rounded_full()
                .bg(color)
                .when(selected, |d| d.border_2().border_color(content(0.8)))
        };
        let colors: Vec<(gpui::Hsla, &'static str, Option<String>)> =
            std::iter::once((content(1.), "Default", None))
                .chain(
                    ACCENTS
                        .iter()
                        .map(|&(c, label)| (rgb(c).into(), label, Some(format!("#{c:06x}")))),
                )
                .collect();
        div()
            .w(px(192.))
            .relative()
            .child(self.accent_anchor.probe())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .px(px(2.))
                    .children(
                        colors
                            .into_iter()
                            .enumerate()
                            .map(|(ix, (color, label, hex))| {
                                div()
                                    .id(("accent-color", ix))
                                    .debug_selector(move || format!("accent-color-{ix}"))
                                    .role(Role::Button)
                                    .aria_label(label)
                                    .aria_selected(preset == Some(ix))
                                    .size(px(20.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(gpui::transparent_black())
                                    .tab_index(0)
                                    .focus_visible(crate::primitives::focus_ring)
                                    .cursor_pointer()
                                    .child(dot(preset == Some(ix), color))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.accent_custom_open = false;
                                        let hex = hex.clone();
                                        this.update(cx, |p| p.accent_color = hex);
                                    }))
                            }),
                    )
                    .child(
                        div()
                            .id("accent-custom")
                            .role(Role::Button)
                            .aria_label("Custom color")
                            .aria_expanded(self.accent_custom_open)
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .tab_index(0)
                            .focus_visible(crate::primitives::focus_ring)
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(14.))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .when(custom.is_some() || self.accent_custom_open, |d| {
                                        d.border_2().border_color(content(0.8))
                                    })
                                    .map(|d| match custom {
                                        Some(c) => d.bg(rgb(c)),
                                        None => d.bg(linear_gradient(
                                            135.,
                                            linear_color_stop(rgb(0xff4d4d), 0.),
                                            linear_color_stop(rgb(0x4d6bff), 1.),
                                        )),
                                    }),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.accent_custom_open = !this.accent_custom_open;
                                if this.accent_custom_open {
                                    let text = this
                                        .prefs
                                        .accent_color
                                        .clone()
                                        .unwrap_or_else(|| "#4da3f5".into());
                                    this.accent_custom.update(cx, |i, cx| {
                                        i.set_text(text, cx);
                                        i.select_range(0..i.content.len(), cx);
                                    });
                                    window.focus(&this.accent_custom.focus_handle(cx), cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when(self.accent_custom_open, |d| {
                d.child(
                    popover(
                        "accent-custom-popover",
                        Anchor::Slot(self.accent_anchor.clone()),
                    )
                    .side(Side::Bottom)
                    .align(Align::End)
                    .width(248.)
                    .padding(8.)
                    .on_dismiss(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.accent_custom_open = false;
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .h(px(30.))
                            .px_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .border_1()
                            .border_color(content(0.1))
                            .child(
                                div()
                                    .size(px(14.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(rgb(custom.unwrap_or(0x4da3f5))),
                            )
                            .child(div().flex_1().min_w_0().child(self.accent_custom.clone())),
                    ),
                )
            })
            .into_any_element()
    }

    /// ChatBackgroundCard: the global image behind every chat pane.
    fn chat_background_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.prefs.clone();
        let image = p
            .chat_background
            .clone()
            .filter(|path| std::path::Path::new(path).is_file());
        let empty = p.chat_background_empty;
        let session = p.chat_background_session;
        let Some(path) = image else {
            let choose = secondary_button("choose-chat-background", "Choose…", false, false)
                .aria_label("Choose a background image")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ChooseBackground)))
                .into_any_element();
            return self.group(
                Some("chat-background"),
                false,
                "Chat background",
                None,
                None,
                vec![self.row(None, true, "Image", None, vec![choose])],
            );
        };
        let preview = div()
            .relative()
            .h(px(144.))
            .child(
                crate::image_memory::preview(std::path::PathBuf::from(path))
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .opacity(empty as f32 / 100.),
            )
            .child(
                div()
                    .absolute()
                    .bottom_3()
                    .right_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        secondary_button("change-chat-background", "Change", false, false)
                            .bg(floating_fill())
                            .on_click(
                                cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ChooseBackground)),
                            ),
                    )
                    .child(
                        secondary_button("remove-chat-background", "Remove", true, false)
                            .bg(floating_fill())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.update(cx, |p| p.chat_background = None)
                            })),
                    ),
            )
            .into_any_element();
        let rows = vec![
            preview,
            self.row(
                None,
                false,
                "Background effect",
                Some(effect_description(&p.chat_background_effect).into()),
                vec![self.segmented(
                    "background-effect",
                    "Background effect",
                    &p.chat_background_effect,
                    &EFFECTS,
                    cx,
                    |this, v, cx| this.update(cx, |p| p.chat_background_effect = v.into()),
                )],
            ),
            self.row(
                None,
                false,
                "Show on",
                None,
                vec![self.segmented(
                    "background-scope",
                    "Show background on",
                    &p.chat_background_scope,
                    &[("empty", "Empty only"), ("all", "All sessions")],
                    cx,
                    |this, v, cx| this.update(cx, |p| p.chat_background_scope = v.into()),
                )],
            ),
            self.row(
                None,
                false,
                "Visibility in empty chats",
                None,
                vec![self.slider(SliderKind::BackgroundEmpty, format!("{empty}%"), false, cx)],
            ),
            self.row(
                None,
                false,
                "Visibility in conversations",
                None,
                vec![self.slider(
                    SliderKind::BackgroundSession,
                    format!("{session}%"),
                    false,
                    cx,
                )],
            ),
            self.row(
                None,
                false,
                "Background dim",
                Some("Higher keeps text easier to read.".into()),
                vec![self.slider(
                    SliderKind::ChatBackgroundDim,
                    format!("{}%", p.chat_background_dim),
                    false,
                    cx,
                )],
            ),
        ];
        self.group(
            Some("chat-background"),
            false,
            "Chat background",
            None,
            None,
            rows,
        )
    }

    /// The ambient procedural backdrop: one thumbnail per kind and the
    /// intensity slider. Each thread can override it from its Thread tools.
    fn chat_backdrop_card(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.prefs.clone();
        let current = p.chat_backdrop_kind();
        let picker = div()
            .p_4()
            .child(
                div()
                    .id("chat-backdrop-picker")
                    .role(Role::RadioGroup)
                    .aria_label("Chat backdrop")
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .children(BackdropKind::ALL.iter().enumerate().map(|(ix, kind)| {
                        let selected = *kind == current;
                        let id = kind.id();
                        div()
                            .id(("chat-backdrop", ix))
                            .debug_selector(move || format!("chat-backdrop-{id}"))
                            .role(Role::RadioButton)
                            .aria_label(kind.label())
                            .aria_selected(selected)
                            .p(px(3.))
                            .rounded_lg()
                            .border_1()
                            .border_color(content(if selected { 0.55 } else { 0.08 }))
                            .tab_index(0)
                            .focus_visible(crate::primitives::focus_ring)
                            .when(selected, |d| d.bg(content(0.06)))
                            .cursor_pointer()
                            .hover(|s| s.bg(content(0.05)))
                            .child(crate::backdrops::thumbnail(*kind))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update(cx, |p| p.chat_backdrop = id.into());
                            }))
                    })),
            )
            .into_any_element();
        let mut rows = vec![picker];
        if current != BackdropKind::None {
            rows.push(self.row(
                None,
                false,
                "Backdrop intensity",
                None,
                vec![self.slider(
                    SliderKind::ChatBackdropIntensity,
                    format!("{}%", p.chat_backdrop_intensity),
                    false,
                    cx,
                )],
            ));
        }
        self.group(
            Some("chat-backdrop"),
            false,
            "Chat backdrop",
            Some("Each thread can pick its own in Thread tools.".into()),
            None,
            rows,
        )
    }

    /// Export/import of the Appearance settings as a versioned JSON theme file.
    fn theme_file_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.row(
            Some("theme-file"),
            false,
            "Theme file",
            None,
            vec![
                secondary_button("import-theme", "Import…", false, false)
                    .debug_selector(|| "import-theme".into())
                    .aria_label("Import theme")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ImportTheme)))
                    .into_any_element(),
                secondary_button("export-theme", "Export…", false, false)
                    .debug_selector(|| "export-theme".into())
                    .aria_label("Export theme")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SettingsEvent::ExportTheme)))
                    .into_any_element(),
            ],
        )
    }
}
