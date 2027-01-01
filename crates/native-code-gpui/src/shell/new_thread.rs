//! New thread chooser: pick where a conversation starts (a project or
//! "Sin proyecto") and its mode (normal coding thread or a Bot chat). Every
//! user-facing New thread entry point opens this dialog; contextual entries
//! preload their project or Bot but remain changeable.
use super::*;
use gpui::{App, EventEmitter, Hsla, KeyDownEvent};
use native_code_core::bot::Bot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Thread,
    Bot,
}

impl Mode {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Thread => "thread",
            Self::Bot => "bot",
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum NewThreadContext {
    Default,
    Project(String),
    Bot(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ProjectChoice {
    /// `None` is the explicit "Sin proyecto" choice (session cwd `~`).
    pub path: Option<String>,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BotChoice {
    pub id: String,
    pub name: String,
    pub role: String,
}

#[derive(Clone, Debug)]
pub(super) struct Picked {
    pub project: Option<String>,
    pub mode: Mode,
    pub bot: Option<String>,
}

pub(super) struct Dismissed;

pub(super) struct Open {
    view: Entity<NewThreadDialog>,
    restore: Option<FocusHandle>,
    _events: Vec<Subscription>,
}

pub(super) struct NewThreadDialog {
    projects: Vec<ProjectChoice>,
    bots: Vec<BotChoice>,
    selected_project: Option<String>,
    selected_mode: Mode,
    selected_bot: Option<String>,
    highlight: usize,
    focus: FocusHandle,
    focused: bool,
}

impl EventEmitter<Picked> for NewThreadDialog {}
impl EventEmitter<Dismissed> for NewThreadDialog {}

impl Focusable for NewThreadDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl NewThreadDialog {
    fn new(
        projects: Vec<ProjectChoice>,
        bots: Vec<BotChoice>,
        selected_project: Option<String>,
        mut selected_mode: Mode,
        selected_bot: Option<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        if selected_mode == Mode::Bot && bots.is_empty() {
            selected_mode = Mode::Thread;
        }
        let highlight = match selected_mode {
            Mode::Thread => projects
                .iter()
                .position(|choice| choice.path == selected_project)
                .unwrap_or(0),
            Mode::Bot => bots
                .iter()
                .position(|bot| Some(&bot.id) == selected_bot.as_ref())
                .unwrap_or(0),
        };
        Self {
            projects,
            bots,
            selected_project,
            selected_mode,
            selected_bot,
            highlight,
            focus: cx.focus_handle(),
            focused: false,
        }
    }

    fn select_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if mode == Mode::Bot && self.bots.is_empty() {
            return;
        }
        if self.selected_mode == mode {
            return;
        }
        self.selected_mode = mode;
        self.highlight = match mode {
            Mode::Thread => self
                .projects
                .iter()
                .position(|choice| choice.path == self.selected_project)
                .unwrap_or(0),
            Mode::Bot => self
                .bots
                .iter()
                .position(|bot| Some(&bot.id) == self.selected_bot.as_ref())
                .unwrap_or(0),
        };
        cx.notify();
    }

    fn select_project(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(choice) = self.projects.get(index) else {
            return;
        };
        self.selected_project = choice.path.clone();
        self.highlight = index;
        cx.notify();
    }

    fn select_bot(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(bot) = self.bots.get(index) else {
            return;
        };
        self.selected_bot = Some(bot.id.clone());
        self.highlight = index;
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.selected_mode == Mode::Bot {
            let Some(bot) = self.selected_bot.clone() else {
                return;
            };
            if !self.bots.iter().any(|candidate| candidate.id == bot) {
                return;
            }
            cx.emit(Picked {
                project: self.selected_project.clone(),
                mode: Mode::Bot,
                bot: Some(bot),
            });
        } else {
            cx.emit(Picked {
                project: self.selected_project.clone(),
                mode: Mode::Thread,
                bot: self.selected_bot.clone(),
            });
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        cx.emit(Dismissed);
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let modifiers = &event.keystroke.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        match key.as_str() {
            "escape" => self.dismiss(cx),
            "enter" => self.confirm(cx),
            "left" | "right" => {
                if !self.bots.is_empty() {
                    let next = match (self.selected_mode, key.as_str()) {
                        (Mode::Thread, "left") | (Mode::Bot, "right") => self.selected_mode,
                        (Mode::Thread, _) => Mode::Bot,
                        (Mode::Bot, _) => Mode::Thread,
                    };
                    self.select_mode(next, cx);
                }
            }
            "1" => self.select_mode(Mode::Thread, cx),
            "2" => self.select_mode(Mode::Bot, cx),
            "up" | "down" => match self.selected_mode {
                Mode::Thread => {
                    let len = self.projects.len();
                    if len == 0 {
                        return;
                    }
                    let current = self
                        .projects
                        .iter()
                        .position(|choice| choice.path == self.selected_project)
                        .unwrap_or(0);
                    let next = if key == "down" {
                        (current + 1) % len
                    } else {
                        (current + len - 1) % len
                    };
                    self.select_project(next, cx);
                }
                Mode::Bot => {
                    let len = self.bots.len();
                    if len == 0 {
                        return;
                    }
                    let current = self
                        .bots
                        .iter()
                        .position(|bot| Some(&bot.id) == self.selected_bot.as_ref())
                        .unwrap_or(0);
                    let next = if key == "down" {
                        (current + 1) % len
                    } else {
                        (current + len - 1) % len
                    };
                    self.select_bot(next, cx);
                }
            },
            _ => return,
        }
        cx.stop_propagation();
    }

    fn mode_button(
        &self,
        id: &'static str,
        label: &'static str,
        mode: Mode,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected_mode == mode;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::RadioButton)
            .aria_label(label)
            .aria_selected(selected)
            .tab_index(if enabled { 0 } else { -1 })
            .when(enabled, |d| d.focus(crate::primitives::focus_ring))
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(7.))
            .h(px(36.))
            .rounded(px(8.))
            .border_1()
            .border_color(if selected {
                content(0.2)
            } else {
                content(0.07)
            })
            .bg(content(if selected { 0.09 } else { 0.02 }))
            .text_size(px(12.5))
            .when(selected, |d| {
                d.text_color(content(1.)).font_weight(FontWeight::MEDIUM)
            })
            .when(!selected, |d| d.text_color(content(0.58)))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(content(0.07)).text_color(content(0.95)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_mode(mode, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.select_mode(mode, cx);
                        }
                    }))
            })
            .when(!enabled, |d| d.opacity(0.35))
            .child(
                icon(
                    if mode == Mode::Thread {
                        "message-square"
                    } else {
                        "bot"
                    },
                    14.,
                )
                .text_color(content(if selected { 0.85 } else { 0.45 })),
            )
            .child(label)
            .into_any_element()
    }

    fn project_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.projects
            .iter()
            .enumerate()
            .map(|(ix, choice)| {
                let selected =
                    self.selected_mode == Mode::Thread && choice.path == self.selected_project;
                let highlighted = self.highlight == ix && self.selected_mode == Mode::Thread;
                div()
                    .id(("new-thread-project", ix))
                    .debug_selector(move || format!("new-thread-project-{ix}"))
                    .role(Role::RadioButton)
                    .aria_label(choice.label.clone())
                    .aria_selected(selected)
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if selected {
                        content(0.18)
                    } else if highlighted {
                        content(0.1)
                    } else {
                        content(0.04)
                    })
                    .bg(content(if selected {
                        0.08
                    } else if highlighted {
                        0.045
                    } else {
                        0.015
                    }))
                    .cursor_pointer()
                    .hover(|s| s.bg(content(0.06)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_project(ix, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.select_project(ix, cx);
                        }
                    }))
                    .child(
                        div()
                            .size(px(28.))
                            .flex_shrink_0()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(content(0.09))
                            .bg(content(0.035))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                icon(
                                    if choice.path.is_some() {
                                        "folder"
                                    } else {
                                        "circle-dashed-hi"
                                    },
                                    14.,
                                )
                                .text_color(content(if selected {
                                    0.8
                                } else {
                                    0.48
                                })),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(17.))
                                    .text_color(content(if selected { 0.98 } else { 0.85 }))
                                    .truncate()
                                    .child(choice.label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .line_height(px(14.))
                                    .text_color(content(0.4))
                                    .truncate()
                                    .child(choice.detail.clone()),
                            ),
                    )
                    .child(
                        div()
                            .size(px(15.))
                            .flex_shrink_0()
                            .rounded_full()
                            .border_1()
                            .border_color(content(if selected { 0.65 } else { 0.18 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |d| {
                                d.child(div().size(px(7.)).rounded_full().bg(content(0.92)))
                            }),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn bot_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.bots
            .iter()
            .enumerate()
            .map(|(ix, bot)| {
                let selected =
                    self.selected_mode == Mode::Bot && Some(&bot.id) == self.selected_bot.as_ref();
                let highlighted = self.highlight == ix && self.selected_mode == Mode::Bot;
                div()
                    .id(("new-thread-bot", ix))
                    .debug_selector(move || format!("new-thread-bot-{ix}"))
                    .role(Role::RadioButton)
                    .aria_label(bot.name.clone())
                    .aria_selected(selected)
                    .tab_index(0)
                    .focus(crate::primitives::focus_ring)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if selected {
                        content(0.18)
                    } else if highlighted {
                        content(0.1)
                    } else {
                        content(0.04)
                    })
                    .bg(content(if selected {
                        0.08
                    } else if highlighted {
                        0.045
                    } else {
                        0.015
                    }))
                    .cursor_pointer()
                    .hover(|s| s.bg(content(0.06)))
                    .on_click(cx.listener(move |this, _, _, cx| this.select_bot(ix, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.select_bot(ix, cx);
                        }
                    }))
                    .child(
                        div()
                            .size(px(28.))
                            .flex_shrink_0()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(content(0.09))
                            .bg(content(0.035))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("bot", 14.).text_color(content(0.65))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(17.))
                                    .text_color(content(if selected { 0.98 } else { 0.85 }))
                                    .truncate()
                                    .child(bot.name.clone()),
                            )
                            .when(!bot.role.trim().is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.5))
                                        .line_height(px(14.))
                                        .text_color(content(0.4))
                                        .truncate()
                                        .child(bot.role.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .size(px(15.))
                            .flex_shrink_0()
                            .rounded_full()
                            .border_1()
                            .border_color(content(if selected { 0.65 } else { 0.18 }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |d| {
                                d.child(div().size(px(7.)).rounded_full().bg(content(0.92)))
                            }),
                    )
                    .into_any_element()
            })
            .collect()
    }
}

impl Render for NewThreadDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let has_bots = !self.bots.is_empty();
        let selected_summary = match self.selected_mode {
            Mode::Thread => self
                .projects
                .iter()
                .find(|choice| choice.path == self.selected_project)
                .map(|choice| choice.label.clone())
                .unwrap_or_else(|| "Sin proyecto".into()),
            Mode::Bot => self
                .bots
                .iter()
                .find(|bot| Some(&bot.id) == self.selected_bot.as_ref())
                .map(|bot| bot.name.clone())
                .unwrap_or_else(|| "Choose a Bot".into()),
        };
        let list_rows = match self.selected_mode {
            Mode::Thread => self.project_rows(cx),
            Mode::Bot => self.bot_rows(cx),
        };
        let can_create =
            self.selected_mode == Mode::Thread || (has_bots && self.selected_bot.is_some());
        div()
            .id("new-thread-dialog")
            .debug_selector(|| "new-thread-dialog".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .role(Role::Dialog)
            .aria_label("New thread")
            .w_full()
            .max_h(px(560.))
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(18.))
                    .pt(px(16.))
                    .pb(px(12.))
                    .border_b_1()
                    .border_color(content(0.07))
                    .flex()
                     .items_start()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(30.))
                            .flex_shrink_0()
                            .rounded(px(9.))
                            .border_1()
                            .border_color(content(0.1))
                            .bg(content(0.045))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("square-plus", 15.).text_color(content(0.78))),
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
                                    .text_size(px(15.))
                                    .line_height(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.98))
                                    .child("New thread"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .line_height(px(16.))
                                    .text_color(content(0.46))
                                    .child("Choose where it starts and how you want to work."),
                            ),
                    ),
            )
            .child(
                div()
                    .px(px(18.))
                    .py(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.42))
                                    .child("MODE"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .child(self.mode_button(
                                        "new-thread-mode-thread",
                                        "Thread",
                                        Mode::Thread,
                                        true,
                                        cx,
                                    ))
                                    .child(self.mode_button(
                                        "new-thread-mode-bot",
                                        "Bot",
                                        Mode::Bot,
                                        has_bots,
                                        cx,
                                    ))
                                    .when(!has_bots, |d| {
                                        d.child(
                                            div()
                                                .self_center()
                                                .text_size(px(10.5))
                                                .text_color(content(0.35))
                                                .child("No Bots yet"),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(content(0.42))
                                    .child(if self.selected_mode == Mode::Thread {
                                        "PROJECT"
                                    } else {
                                        "BOT"
                                    }),
                            )
                            .child(
                                div()
                                    .id("new-thread-list")
                                    .max_h(px(270.))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .children(list_rows),
                            )
                            .when(self.selected_mode == Mode::Bot, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.5))
                                        .line_height(px(14.5))
                                        .text_color(content(0.38))
                                        .child("Bot chats use the Bot's own workspace, models and assigned projects."),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .px(px(18.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(content(0.07))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(content(0.5))
                                    .truncate()
                                    .child(format!("Will open in {selected_summary}")),
                            )
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(content(0.32))
                                    .child("↑↓ select · ←→ mode · Enter create · Esc cancel"),
                            ),
                    )
                    .child(
                        div()
                            .id("new-thread-cancel")
                            .debug_selector(|| "new-thread-cancel".into())
                            .role(Role::Button)
                            .aria_label("Cancel")
                            .tab_index(0)
                            .focus(crate::primitives::focus_ring)
                            .cursor_pointer()
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(content(0.12))
                            .flex()
                            .items_center()
                            .text_size(px(12.))
                            .text_color(content(0.72))
                            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx)))
                            .on_key_down(cx.listener(
                                |this, event: &KeyDownEvent, _, cx| {
                                    if matches!(
                                        event.keystroke.key.as_str(),
                                        "enter" | "space"
                                    ) {
                                        cx.stop_propagation();
                                        this.dismiss(cx);
                                    }
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("new-thread-create")
                            .debug_selector(|| "new-thread-create".into())
                            .role(Role::Button)
                            .aria_label(if self.selected_mode == Mode::Bot {
                                "Open Bot chat"
                            } else {
                                "Create thread"
                            })
                            .tab_index(if can_create { 0 } else { -1 })
                            .when(can_create, |d| d.focus(crate::primitives::focus_ring))
                            .h(px(30.))
                            .px(px(13.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .bg(content(0.92))
                            .text_color(inverse_ink())
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .when(can_create, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(content(0.82)))
                                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
                                    .on_key_down(cx.listener(
                                        |this, event: &KeyDownEvent, _, cx| {
                                            if matches!(
                                                event.keystroke.key.as_str(),
                                                "enter" | "space"
                                            ) {
                                                cx.stop_propagation();
                                                this.confirm(cx);
                                            }
                                        },
                                    ))
                            })
                            .when(!can_create, |d| d.opacity(0.4))
                            .child(if self.selected_mode == Mode::Bot {
                                "Open Bot"
                            } else {
                                "Create thread"
                            }),
                    ),
            )
    }
}

fn inverse_ink() -> Hsla {
    let mut ink = shell_fill();
    ink.a = 1.;
    ink
}

impl Shell {
    fn new_thread_projects(&self) -> Vec<ProjectChoice> {
        let mut choices = vec![ProjectChoice {
            path: None,
            label: "Sin proyecto".into(),
            detail: "A normal thread without a project folder".into(),
        }];
        let mut seen = HashSet::new();
        let mut paths = self.workspace.projects.clone();
        if !self.workspace.project.is_empty()
            && self.workspace.project != "~"
            && !paths.iter().any(|path| path == &self.workspace.project)
        {
            paths.push(self.workspace.project.clone());
        }
        for path in paths {
            if path.is_empty() || path == "~" || !seen.insert(path.clone()) {
                continue;
            }
            choices.push(ProjectChoice {
                label: self.project_label(&path),
                detail: path.clone(),
                path: Some(path),
            });
        }
        choices
    }

    fn new_thread_bots(&self, cx: &App) -> Vec<BotChoice> {
        let Some(bots) = &self.bots else {
            return Vec::new();
        };
        let mut bots: Vec<BotChoice> = bots
            .read(cx)
            .roster
            .bots
            .iter()
            .filter(|bot: &&Bot| !bot.archived)
            .map(|bot| BotChoice {
                id: bot.id.clone(),
                name: bot.label().to_owned(),
                role: bot.role.clone(),
            })
            .collect();
        bots.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        bots
    }

    pub(super) fn request_new_thread(
        &mut self,
        context: NewThreadContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_new_thread_dialog(context, window, cx);
    }

    #[cfg(test)]
    pub(crate) fn new_thread_open(&self) -> bool {
        self.new_thread.is_some()
    }
    /// What the open chooser would create: `(project, mode)`.
    #[cfg(test)]
    pub(super) fn new_thread_selection(&self, cx: &App) -> Option<(Option<String>, Mode)> {
        let dialog = self.new_thread.as_ref()?.view.read(cx);
        Some((dialog.selected_project.clone(), dialog.selected_mode))
    }

    /// Called from a Bot's own top bar: preloads that Bot in the chooser.
    pub(crate) fn request_new_thread_for_bot(
        &mut self,
        bot: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A click inside the Bots view holds it, and the dialog lists its Bots.
        let shell = cx.entity();
        window.defer(cx, move |window, cx| {
            shell.update(cx, |shell, cx| {
                shell.open_new_thread_dialog(NewThreadContext::Bot(bot), window, cx);
            });
        });
    }

    pub(super) fn open_new_thread_dialog(
        &mut self,
        context: NewThreadContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menu(cx);
        self.close_preview(cx);
        let restore = self
            .new_thread
            .as_ref()
            .and_then(|open| open.restore.clone())
            .or_else(|| window.focused(cx));
        let mut projects = self.new_thread_projects();
        let bots = self.new_thread_bots(cx);
        let active_bot = self
            .bots
            .as_ref()
            .and_then(|bots| bots.read(cx).active.clone())
            .filter(|id| bots.iter().any(|bot| &bot.id == id));
        let prefs = self.workspace.preferences.clone();
        let current_project = (self.workspace.project != "~"
            && !self.workspace.project.is_empty()
            && projects
                .iter()
                .any(|choice| choice.path.as_deref() == Some(self.workspace.project.as_str())))
        .then(|| self.workspace.project.clone());
        let remembered = match prefs.new_thread_project.as_deref() {
            Some("~") => Some(None),
            Some(path) => projects
                .iter()
                .any(|choice| choice.path.as_deref() == Some(path))
                .then(|| Some(path.to_owned())),
            None => None,
        };
        let preferred_project = remembered.flatten().or(current_project);
        let preferred_bot = prefs
            .new_thread_bot
            .clone()
            .filter(|id| bots.iter().any(|bot| &bot.id == id))
            .or_else(|| active_bot.clone())
            .or_else(|| bots.first().map(|bot| bot.id.clone()));
        let (selected_project, selected_mode, selected_bot) = match context {
            NewThreadContext::Project(path) => {
                if !projects
                    .iter()
                    .any(|choice| choice.path.as_deref() == Some(path.as_str()))
                {
                    projects.push(ProjectChoice {
                        label: self.project_label(&path),
                        detail: path.clone(),
                        path: Some(path.clone()),
                    });
                }
                (Some(path), Mode::Thread, preferred_bot)
            }
            NewThreadContext::Bot(id) => {
                let bot = bots
                    .iter()
                    .any(|bot| bot.id == id)
                    .then_some(id)
                    .or(preferred_bot);
                (preferred_project, Mode::Bot, bot)
            }
            NewThreadContext::Default => {
                let mode = if active_bot.is_some()
                    || (prefs.new_thread_mode.as_deref() == Some("bot") && !bots.is_empty())
                {
                    Mode::Bot
                } else {
                    Mode::Thread
                };
                (preferred_project, mode, preferred_bot)
            }
        };
        let view = cx.new(|cx| {
            NewThreadDialog::new(
                projects,
                bots,
                selected_project,
                selected_mode,
                selected_bot,
                cx,
            )
        });
        let picked = cx.subscribe_in(&view, window, |this, _, event: &Picked, window, cx| {
            let picked = event.clone();
            this.close_new_thread_dialog(window, cx);
            this.commit_new_thread(picked, window, cx);
        });
        let dismissed = cx.subscribe_in(&view, window, |this, _, _: &Dismissed, window, cx| {
            this.close_new_thread_dialog(window, cx);
        });
        window.focus(&view.focus_handle(cx), cx);
        self.new_thread = Some(Open {
            view,
            restore,
            _events: vec![picked, dismissed],
        });
        cx.notify();
    }

    fn close_new_thread_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.new_thread.take() {
            if let Some(restore) = open.restore {
                window.focus(&restore, cx);
            } else {
                self.focus_workspace(window, cx);
            }
        }
        cx.notify();
    }

    fn commit_new_thread(&mut self, picked: Picked, window: &mut Window, cx: &mut Context<Self>) {
        {
            let prefs = &mut self.workspace.preferences;
            prefs.new_thread_project = Some(match &picked.project {
                Some(path) if path != "~" && !path.is_empty() => path.clone(),
                _ => "~".into(),
            });
            prefs.new_thread_mode = Some(picked.mode.id().into());
            if let Some(bot) = &picked.bot {
                prefs.new_thread_bot = Some(bot.clone());
            }
        }
        self.persist(cx);
        if picked.mode == Mode::Bot {
            let Some(bot) = picked.bot else {
                return;
            };
            self.leave_app_views(cx);
            if let Some(bots) = self.bots.clone() {
                bots.update(cx, |bots, cx| bots.open(&bot, window, cx));
            }
            self.invalidate_chrome(cx);
            cx.notify();
            return;
        }
        let target = picked.project.unwrap_or_else(|| "~".into());
        // A normal thread without a project uses `~` as its session cwd. The
        // provider executes in the user's home folder (see runtime.rs) while
        // the session remains project-less across the app.
        self.workspace.add_project(&target);
        if self.workspace.project != target {
            self.switch_project_for_new_thread(target, cx);
        } else {
            self.leave_app_views(cx);
            self.close_preview(cx);
            if let Some(bots) = self.bots.clone() {
                bots.update(cx, |bots, cx| bots.close(cx));
            }
        }
        self.create_session(self.default_choice(), false, cx);
        self.invalidate_chrome(cx);
        cx.notify();
    }

    /// Switches the active project for a New thread without restoring an old
    /// tab or spawning an extra blank session (`select_project` does both).
    fn switch_project_for_new_thread(&mut self, path: String, cx: &mut Context<Self>) {
        self.selected_sessions.clear();
        self.selection_anchor = None;
        self.sidebar_target = None;
        self.navigation_revision += 1;
        self.leave_app_views(cx);
        self.leave_app_search(cx);
        self.close_preview(cx);
        if let Some(bots) = self.bots.clone() {
            bots.update(cx, |bots, cx| bots.close(cx));
        }
        self.workspace.project = path.clone();
        self.workspace.active = None;
        self.workspace.collapsed.remove(&path);
        self.persist(cx);
    }

    pub(super) fn new_thread_modal(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.new_thread.as_ref()?;
        let viewport = window.viewport_size();
        let width = 520f32.min(viewport.width.as_f32() - 32.);
        let anchor = Anchor::Point(gpui::point(
            px((viewport.width.as_f32() - width) / 2.),
            px(((viewport.height.as_f32() - 520.) / 2.).max(24.)),
        ));
        let weak = cx.weak_entity();
        Some(
            div()
                .absolute()
                .size_full()
                .child(crate::modal::scrim("new-thread-scrim"))
                .child(
                    popover("new-thread-modal", anchor)
                        .modal_surface(self.workspace.boxy_layout())
                        .width(width)
                        .gap(0.)
                        .max_height(viewport.height.as_f32() - 32.)
                        .priority(90)
                        .on_dismiss(move |window, cx| {
                            let _ = weak
                                .update(cx, |this, cx| this.close_new_thread_dialog(window, cx));
                        })
                        .child(open.view.clone()),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{TestAppContext, VisualTestContext};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn projects() -> Vec<ProjectChoice> {
        vec![
            ProjectChoice {
                path: None,
                label: "Sin proyecto".into(),
                detail: "A normal thread without a project folder".into(),
            },
            ProjectChoice {
                path: Some("/work/app".into()),
                label: "app".into(),
                detail: "/work/app".into(),
            },
        ]
    }

    fn bots() -> Vec<BotChoice> {
        vec![BotChoice {
            id: "bot-1".into(),
            name: "Atlas".into(),
            role: "Project helper".into(),
        }]
    }

    #[allow(clippy::type_complexity)]
    fn open_dialog(
        cx: &mut TestAppContext,
        mode: Mode,
        project: Option<String>,
    ) -> (
        gpui::WindowHandle<NewThreadDialog>,
        Rc<RefCell<Vec<Picked>>>,
        Rc<RefCell<usize>>,
        (Subscription, Subscription),
    ) {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let dismissed = Rc::new(RefCell::new(0usize));
        let project_for_dialog = project.clone();
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|cx| {
                    NewThreadDialog::new(
                        projects(),
                        bots(),
                        project_for_dialog,
                        mode,
                        Some("bot-1".into()),
                        cx,
                    )
                })
            })
            .unwrap()
        });
        let out = picked.clone();
        let out_dismiss = dismissed.clone();
        let events = window
            .update(cx, |_, _, cx| {
                let entity = cx.entity();
                (
                    cx.subscribe(&entity, move |_, _, event: &Picked, _| {
                        out.borrow_mut().push(event.clone());
                    }),
                    cx.subscribe(&entity, move |_, _, _: &Dismissed, _| {
                        *out_dismiss.borrow_mut() += 1;
                    }),
                )
            })
            .unwrap();
        cx.run_until_parked();
        (window, picked, dismissed, events)
    }

    #[gpui::test]
    fn dialog_keyboard_switches_mode_and_chooses_sin_proyecto(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, picked, dismissed, _events) =
            open_dialog(cx, Mode::Thread, Some("/work/app".into()));
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("new-thread-dialog").is_some());
        // Right switches to Bot mode; Enter creates the prefilled Bot chat.
        cx.simulate_keystrokes(window.into(), "right");
        cx.run_until_parked();
        window
            .update(cx, |dialog, _, _| {
                assert_eq!(dialog.selected_mode, Mode::Bot)
            })
            .unwrap();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(picked.borrow().len(), 1);
        let chosen = picked.borrow()[0].clone();
        assert_eq!(chosen.mode, Mode::Bot);
        assert_eq!(chosen.bot.as_deref(), Some("bot-1"));

        // Escape dismisses without choosing.
        visual.refresh().unwrap();
        cx.simulate_keystrokes(window.into(), "escape");
        cx.run_until_parked();
        assert_eq!(*dismissed.borrow(), 1);

        // Down selects "Sin proyecto"; Enter creates a normal project-less thread.
        let (window, picked, _, _events) = open_dialog(cx, Mode::Thread, Some("/work/app".into()));
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        cx.simulate_keystrokes(window.into(), "down");
        cx.run_until_parked();
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(picked.borrow().len(), 1);
        let chosen = picked.borrow()[0].clone();
        assert_eq!(chosen.mode, Mode::Thread);
        assert_eq!(chosen.project, None);
    }

    #[gpui::test]
    fn shell_new_thread_creates_a_real_no_project_thread_and_remembers_it(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (window, _, _) = crate::shell::tests::window(cx);
        window
            .update(cx, |shell, window, cx| {
                shell.open_new_thread_dialog(NewThreadContext::Default, window, cx);
            })
            .unwrap();
        let visual = &mut VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(visual.debug_bounds("new-thread-dialog").is_some());
        assert!(visual.debug_bounds("new-thread-project-0").is_some());
        // Pick Sin proyecto and create.
        let bounds = visual.debug_bounds("new-thread-project-0").unwrap();
        visual.simulate_click(bounds.center(), Default::default());
        visual.refresh().unwrap();
        let create = visual.debug_bounds("new-thread-create").unwrap();
        visual.simulate_click(create.center(), Default::default());
        for _ in 0..80 {
            cx.run_until_parked();
            let done = window
                .update(cx, |shell, _, _| {
                    shell.workspace.active.is_some_and(|id| {
                        shell
                            .session_summaries
                            .get(&id)
                            .is_some_and(|summary| summary.cwd == "~")
                    })
                })
                .unwrap();
            if done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        window
            .update(cx, |shell, _, _| {
                assert_eq!(shell.workspace.project, "~");
                assert_eq!(shell.project_label("~"), "Sin proyecto");
                assert_eq!(
                    shell.workspace.preferences.new_thread_project.as_deref(),
                    Some("~")
                );
                assert_eq!(
                    shell.workspace.preferences.new_thread_mode.as_deref(),
                    Some("thread")
                );
                let active = shell.workspace.active.unwrap();
                assert_eq!(shell.session_summaries.get(&active).unwrap().cwd, "~");
                assert!(shell.new_thread.is_none());
            })
            .unwrap();

        // Reopening prefills Sin proyecto from the remembered choice.
        window
            .update(cx, |shell, window, cx| {
                shell.open_new_thread_dialog(NewThreadContext::Default, window, cx);
            })
            .unwrap();
        window
            .update(cx, |shell, _, cx| {
                let open = shell.new_thread.as_ref().unwrap();
                let dialog = open.view.read(cx);
                assert_eq!(dialog.selected_mode, Mode::Thread);
                assert_eq!(dialog.selected_project, None);
            })
            .unwrap();
    }
}
