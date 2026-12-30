//! React's command names, defaults, scopes, filter and shortcut recorder.
use crate::{
    settings::{
        Preferences, SettingsView,
        widgets::{Tone, icon_action, note, notice, search_box, titled},
    },
    theme::*,
};
use gpui::{AnyElement, Context, FontWeight, Role, div, prelude::*, px};
#[derive(Clone, Copy)]
pub(crate) struct Binding {
    pub command: &'static str,
    pub keys: &'static str,
    pub when: &'static str,
    pub fixed: bool,
}
pub(crate) const BINDINGS: &[Binding] = &[
    Binding {
        command: "App: Settings",
        keys: "⌘,",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Marketplace",
        keys: "⌘⇧M",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Search",
        keys: "⌘K",
        when: "Always",
        fixed: false,
    },
    #[cfg(target_os = "macos")]
    Binding {
        command: "App: Focus Prompt",
        keys: "⌘L",
        when: "Active chat or session",
        fixed: false,
    },
    Binding {
        command: "App: Go to File",
        keys: "⌘P",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Command Palette",
        keys: "⌘⇧P",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Find in Files",
        keys: "⌘⇧F",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Open Project",
        keys: "⌘O",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: New Claude",
        keys: "⌘⇧N",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Quick Composer",
        keys: "⌘⇧Space",
        when: "Anywhere",
        fixed: false,
    },
    Binding {
        command: "App: Ask the Screen",
        keys: "⌥Q",
        when: "Anywhere",
        fixed: false,
    },
    Binding {
        command: "App: Toggle Sidebar",
        keys: "⌘B",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Toggle Session Sidebar",
        keys: "⌘⇧B",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "App: Switch Model",
        keys: "⌘.",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Toggle Floating Browser",
        keys: "⌘⌥P",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Toggle Layout",
        keys: "⌘⇧L",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Toggle Workspace Style",
        keys: "⌘⌥L",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Reload",
        keys: "⌘⇧R",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Zoom In",
        keys: "⌘+",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Zoom Out",
        keys: "⌘-",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "View: Reset Zoom",
        keys: "⌘0",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: New",
        keys: "⌘T",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Close Others",
        keys: "⌘⌥T",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Close All",
        keys: "⌘⇧W",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Next",
        keys: "⌘⇧]",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Previous",
        keys: "⌘⇧[",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Cycle Next",
        keys: "⌃Tab",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Cycle Previous",
        keys: "⌃⇧Tab",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Back",
        keys: "⌘[",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Forward",
        keys: "⌘]",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Activate 1–8",
        keys: "⌘1 … ⌘8",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Tab: Activate Last",
        keys: "⌘9",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Session: Archive",
        keys: "⌘⇧A",
        when: "sessionFocus && !overlay",
        fixed: false,
    },
    Binding {
        command: "Session: Stop",
        keys: "Esc",
        when: "sessionBusy && !terminalFocus",
        fixed: true,
    },
    Binding {
        command: "Session: Previous",
        keys: "⌘⇧↑",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Session: Next",
        keys: "⌘⇧↓",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Session: Previous in Current Tab",
        keys: "⌘↑",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Session: Next in Current Tab",
        keys: "⌘↓",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Project: Previous",
        keys: "⌘⇧←",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Project: Next",
        keys: "⌘⇧→",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Project: Move Back",
        keys: "⌘⌥⇧←",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Project: Move Forward",
        keys: "⌘⌥⇧→",
        when: "!overlay && (!textFocus || emptyComposer)",
        fixed: false,
    },
    Binding {
        command: "Pane: Close",
        keys: "⌘W",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Pane: Split Right",
        keys: "⌘D",
        when: "!editorFocus",
        fixed: false,
    },
    Binding {
        command: "Pane: Split Down",
        keys: "⌘⇧D",
        when: "!editorFocus",
        fixed: false,
    },
    Binding {
        command: "Pane: Focus Left",
        keys: "⌘⌥←",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Pane: Focus Right",
        keys: "⌘⌥→",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Pane: Focus Up",
        keys: "⌘⌥↑",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Pane: Focus Down",
        keys: "⌘⌥↓",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Terminal: New",
        keys: "⌘`",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Terminal: Split Right",
        keys: "⌘⇧`",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Terminal: Toggle Dock",
        keys: "⌘J",
        when: "Always",
        fixed: false,
    },
    Binding {
        command: "Editor: Find",
        keys: "⌘F",
        when: "editorFocus",
        fixed: false,
    },
    Binding {
        command: "Editor: Replace",
        keys: "⌘⌥F",
        when: "editorFocus",
        fixed: false,
    },
    Binding {
        command: "Chat: Toggle Dictation",
        keys: "⌘⌥V",
        when: "Active chat or session",
        fixed: false,
    },
];
pub(super) fn quick_composer_label(p: &Preferences) -> String {
    p.keybindings
        .get("App: Quick Composer")
        .and_then(|s| s.clone())
        .map(|s| shortcut_label(&s))
        .unwrap_or_else(|| "⌘⇧Space".into())
}
/// A command's shortcut as shown, honoring the user's rebinding; `None`
/// once they have disabled it.
pub(crate) fn command_shortcut(p: &Preferences, command: &str) -> Option<String> {
    match p.keybindings.get(command) {
        Some(Some(s)) => Some(shortcut_label(s)),
        Some(None) => None,
        None => {
            let keys = BINDINGS.iter().find(|r| r.command == command)?.keys;
            Some(if cfg!(target_os = "macos") {
                keys.into()
            } else {
                keys.replace('⌘', "Ctrl+")
                    .replace('⇧', "Shift+")
                    .replace('⌥', "Alt+")
                    .replace('⌃', "Ctrl+")
            })
        }
    }
}
pub(crate) fn shortcut_label(shortcut: &str) -> String {
    let parts: Vec<_> = shortcut.split('-').collect();
    let mut label = String::new();
    for part in parts {
        label.push_str(&match part {
            "cmd" => "⌘".into(),
            "ctrl" => if cfg!(target_os = "macos") {
                "⌃"
            } else {
                "Ctrl+"
            }
            .into(),
            "alt" => if cfg!(target_os = "macos") {
                "⌥"
            } else {
                "Alt+"
            }
            .into(),
            "shift" => if cfg!(target_os = "macos") {
                "⇧"
            } else {
                "Shift+"
            }
            .into(),
            "space" => "Space".into(),
            "up" => "↑".into(),
            "down" => "↓".into(),
            "left" => "←".into(),
            "right" => "→".into(),
            "tab" => "Tab".into(),
            key => key.to_uppercase(),
        });
    }
    label
}
/// The height of every line in the list.
const ROW: f32 = 42.;
enum Line {
    Area(&'static str),
    Shortcut(Binding),
}
/// Where a shortcut works, in words; nothing when it always does.
fn condition(when: &str) -> Option<&'static str> {
    Some(match when {
        "sessionFocus && !overlay" => "in a session",
        "sessionBusy && !terminalFocus" => "while an agent works",
        "!overlay && (!textFocus || emptyComposer)" => "outside text",
        "!editorFocus" => "outside the editor",
        "editorFocus" => "in the editor",
        "Active chat or session" => "in a chat",
        "Anywhere" => "from any app",
        _ => return None,
    })
}
impl SettingsView {
    pub(super) fn keybindings_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let query = self.keybinding_query.trim().to_lowercase();
        let mut rows: Vec<_> = BINDINGS
            .iter()
            .filter(|r| cfg!(target_os = "macos") || r.command != "App: Quick Composer")
            .filter(|r| crate::platform::ask_screen() || r.command != "App: Ask the Screen")
            .filter(|r| {
                format!("{} {} {}", r.command, self.binding_label(r), r.when)
                    .to_lowercase()
                    .contains(&query)
            })
            .copied()
            .collect();
        // The table goes by feature; the page keeps each area in one place.
        let area_of = |command: &'static str| command.split_once(": ").map_or("", |(area, _)| area);
        let mut areas: Vec<&str> = Vec::new();
        for row in &rows {
            if !areas.contains(&area_of(row.command)) {
                areas.push(area_of(row.command));
            }
        }
        rows.sort_by_key(|row| areas.iter().position(|area| *area == area_of(row.command)));
        // One row per shortcut, under a row naming its area.
        let mut lines = Vec::with_capacity(rows.len() + 12);
        let mut area = "";
        for row in rows {
            let of = area_of(row.command);
            if of != area {
                area = of;
                lines.push(Line::Area(of));
            }
            lines.push(Line::Shortcut(row));
        }
        let mut children = Vec::new();
        if lines.is_empty() {
            children.push(note("No matching shortcuts"));
        } else {
            children.push(
                self.windowed_rows("keybindings", lines.len(), ROW, cx, |ix, cx| {
                    match lines[ix] {
                        Line::Area(area) => div()
                            .size_full()
                            .flex()
                            .items_center()
                            .px_4()
                            .bg(content(0.03))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(content(0.5))
                            .child(area)
                            .into_any_element(),
                        Line::Shortcut(row) => self.shortcut_row(row, cx),
                    }
                }),
            );
        }
        let mut page = Vec::new();
        if let Some(error) = &self.recording_error {
            page.push(notice("shortcut-error", Tone::Bad, error.clone(), None));
        }
        page.push(
            self.group(
                None,
                true,
                titled(
                    "Shortcuts",
                    "Click a shortcut, then press the new keys. Delete turns it off, Escape cancels.",
                ),
                None,
                Some(
                    search_box(self.keybinding_filter.clone())
                        .w(px(200.))
                        .into_any_element(),
                ),
                children,
            ),
        );
        page
    }
    pub(super) fn shortcut_row(&self, row: Binding, cx: &mut Context<Self>) -> AnyElement {
        let command = row.command;
        let recording = self.recording.as_deref() == Some(command);
        let modified = self.prefs.keybindings.contains_key(command);
        let disabled = self.prefs.keybindings.get(command) == Some(&None);
        let label = if recording {
            if self.recording_preview.is_empty() {
                "Press keys…".into()
            } else {
                self.recording_preview.clone()
            }
        } else {
            self.binding_label(&row)
        };
        let name = command.split_once(": ").map_or(command, |(_, name)| name);
        div()
            .size_full()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .text_size(px(13.))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .items_baseline()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(content(if disabled { 0.45 } else { 0.95 }))
                            .child(name),
                    )
                    .when_some(condition(row.when), |d, when| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.5))
                                .text_color(content(0.4))
                                .child(when),
                        )
                    }),
            )
            .when(modified, |d| {
                d.child(
                    icon_action(
                        gpui::SharedString::from(format!("reset-{command}")),
                        format!("Reset {command} shortcut"),
                        "rotate-ccw",
                        24.,
                        13.,
                        0.5,
                        false,
                    )
                    .debug_selector(move || format!("reset-shortcut-{command}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.update(cx, |p| {
                            p.keybindings.remove(command);
                        })
                    })),
                )
            })
            .child(
                div()
                    .id(gpui::SharedString::from(format!("shortcut-{command}")))
                    .debug_selector(move || format!("shortcut-{command}"))
                    .role(if row.fixed { Role::Label } else { Role::Button })
                    .aria_label(if row.fixed {
                        format!("{command} shortcut")
                    } else {
                        format!("Change {command} shortcut")
                    })
                    .h(px(26.))
                    .min_w(px(44.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(if recording {
                        accent_color()
                    } else {
                        gpui::transparent_black()
                    })
                    .px(px(9.))
                    .font_family(crate::fonts::mono())
                    .text_size(px(11.5))
                    .text_color(content(if disabled { 0.4 } else { 0.8 }))
                    .child(label)
                    .when(!row.fixed, |d| {
                        d.bg(content(0.06))
                            .tab_index(0)
                            .focus_visible(crate::primitives::focus_ring)
                            .cursor_pointer()
                            .hover(|s| s.bg(content(0.11)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.recording = Some(command.into());
                                this.recording_preview.clear();
                                this.recording_error = None;
                                window.focus(&this.recorder_focus, cx);
                                cx.notify();
                            }))
                    }),
            )
            .into_any_element()
    }
    fn binding_label(&self, row: &Binding) -> String {
        command_shortcut(&self.prefs, row.command).unwrap_or_else(|| "Disabled".into())
    }
    pub(in crate::settings) fn record_key(
        &mut self,
        key: &gpui::Keystroke,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = self.recording.clone() else {
            return;
        };
        cx.stop_propagation();
        if key.key == "escape" || key.key == "tab" {
            self.recording = None;
            cx.notify();
            return;
        }
        if matches!(
            key.key.as_str(),
            "platform" | "control" | "alt" | "shift" | "function"
        ) {
            return;
        }
        let bare = !key.modifiers.platform
            && !key.modifiers.control
            && !key.modifiers.alt
            && !key.modifiers.shift;
        if bare && matches!(key.key.as_str(), "backspace" | "delete") {
            self.recording = None;
            self.update(cx, |p| {
                p.keybindings.insert(command, None);
            });
            return;
        }
        let shortcut = key.unparse();
        self.recording_preview = shortcut_label(&shortcut);
        if bare || (!key.modifiers.platform && !key.modifiers.control && !key.modifiers.alt) {
            self.recording_error = Some("Use Command, Control, or Option with a key.".into());
            cx.notify();
            return;
        }
        if command == "Tab: Activate 1–8"
            && !matches!(
                key.key.as_str(),
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8"
            )
        {
            self.recording_error = Some("Tab: Activate 1–8 needs a number key from 1 to 8".into());
            cx.notify();
            return;
        }
        if let Some(other) = BINDINGS.iter().find(|r| {
            r.command != command
                && (default_shortcuts(r).contains(&shortcut)
                    || self
                        .prefs
                        .keybindings
                        .get(r.command)
                        .and_then(|s| s.as_ref())
                        == Some(&shortcut))
        }) {
            self.recording_error = Some(format!("Already used by {}", other.command));
            cx.notify();
            return;
        }
        self.recording = None;
        self.recording_error = None;
        self.update(cx, |p| {
            p.keybindings.insert(command, Some(shortcut));
        });
    }
}

fn default_shortcuts(row: &Binding) -> Vec<String> {
    let shortcut = row
        .keys
        .replace(
            '⌘',
            if cfg!(target_os = "macos") {
                "cmd-"
            } else {
                "ctrl-"
            },
        )
        .replace('⌃', "ctrl-")
        .replace('⌥', "alt-")
        .replace('⇧', "shift-")
        .replace('↑', "up")
        .replace('↓', "down")
        .replace('←', "left")
        .replace('→', "right")
        .replace('+', "=")
        .to_lowercase();
    let chords = if shortcut.contains('…') {
        let prefix = shortcut.split('1').next().unwrap_or("");
        (1..=8).map(|i| format!("{prefix}{i}")).collect()
    } else {
        vec![shortcut]
    };
    chords
        .into_iter()
        .filter_map(|s| gpui::Keystroke::parse(&s).ok().map(|s| s.unparse()))
        .collect()
}
