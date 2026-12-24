//! FloatingMonoChat.tsx: the menu bar's chat panel. It floats over other
//! apps without activating Native Code, and its rail moves between Monos without
//! touching the workspace window's selection.
use super::*;
use gpui::{Bounds, WindowBounds, WindowKind, WindowOptions, point, size};
/// A 464pt conversation plus the 56pt Mono rail beside it.
const WIDTH: f32 = 520.;
const HEIGHT: f32 = 640.;
const MARGIN: f32 = 12.;
pub(super) struct Floating {
    owner: Entity<Monos>,
    selected: String,
    /// Hidden panels are kept for reuse; only a shown one owns its chat.
    shown: bool,
    /// The Mono whose composer last received focus here.
    focused: Option<String>,
    /// Focus the composer on the first render after a user-initiated open.
    /// Opens without focus must not steal it from the current app.
    focus_on_open: bool,
    window_configured: bool,
    activation: Option<Subscription>,
    /// Repaint the header while the selected chat streams or changes state.
    chat_observation: Option<(String, Subscription)>,
    _observe: Subscription,
}
fn hide(window: &mut Window) {
    #[cfg(all(target_os = "macos", not(test)))]
    crate::traffic_lights::hide(window);
    #[cfg(any(not(target_os = "macos"), test))]
    window.remove_window();
}
/// Blank chrome moves the panel, as `data-tauri-drag-region` does.
fn drag(window: &mut Window) {
    #[cfg(not(target_os = "windows"))]
    window.start_window_move();
    #[cfg(target_os = "windows")]
    let _ = window;
}
/// A header button: 28pt, and it never starts a window move.
fn header_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
) -> gpui::Stateful<gpui::Div> {
    icon_button_hover(id, label, path, 0.08)
        .size(px(28.))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
fn status_label(state: &str) -> &'static str {
    match state {
        "thinking" => "Thinking",
        "working" => "Working",
        "waiting" => "Waiting",
        "blocked" => "Blocked",
        "done" => "Done",
        _ => "Idle",
    }
}
/// MonoStatusDot and MonoStatus's dot: amber when it needs you, the Mono's
/// color while it works under color palettes, grey at rest. The strictly
/// monochrome default reads state through luminance steps and keeps the
/// semantic amber for "needs you"; the bot's color stays on its avatar.
pub(crate) fn status_fill(state: &str, color: u32) -> gpui::Hsla {
    if crate::theme::accent_is_neutral() {
        return match state {
            "waiting" | "blocked" => status_warn(),
            "working" => content(0.9),
            "done" => content(0.5),
            _ => content(0.3),
        };
    }
    match state {
        "working" | "done" => rgb(color).into(),
        "waiting" | "blocked" => accent_color(),
        _ => content(0.3),
    }
}

/// The ink of a bot's status text: semantic amber when it needs you in the
/// monochrome default, the accent under color palettes, quiet ink otherwise.
pub(crate) fn status_ink(state: &str, resting: f32) -> gpui::Hsla {
    if matches!(state, "waiting" | "blocked") {
        if crate::theme::accent_is_neutral() {
            status_warn()
        } else {
            accent_color()
        }
    } else {
        content(resting)
    }
}
impl Floating {
    #[cfg(test)]
    pub(super) fn focus_on_open(&self) -> bool {
        self.focus_on_open
    }

    #[cfg(test)]
    pub(super) fn focused(&self) -> Option<&str> {
        self.focused.as_deref()
    }

    fn select(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = id.clone();
        self.focused = None;
        self.owner.update(cx, |owner, cx| {
            let key = owner.selected_key(&id);
            owner.ensure_chat(&key, cx);
            // The workspace may now show, or stop deferring to, this chat.
            cx.notify();
        });
        self.focus_chat(window, cx);
        if window.is_window_active() {
            let owner = self.owner.clone();
            let id = self.selected.clone();
            cx.defer_in(window, move |_, _, cx| {
                owner.update(cx, |owner, cx| owner.mark_seen(&id, cx));
            });
        }
        cx.notify();
    }
    fn focus_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.owner.read(cx).selected_key(&self.selected);
        if self.focused.as_deref() == Some(&key) {
            return;
        }
        if let Some(chat) = self.owner.read(cx).selected_chat(&self.selected) {
            window.focus(&chat.read(cx).input.focus_handle(cx), cx);
            self.focused = Some(key);
            self.focus_on_open = false;
        }
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown = false;
        self.focused = None;
        hide(window);
        self.owner.update(cx, |owner, cx| owner.changed(cx));
    }
    fn rail(&self, roster: Vec<Mono>, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = self.owner.read(cx);
        let states: HashMap<String, String> = roster
            .iter()
            .map(|m| (m.id.clone(), owner.bot_state_of(&m.id, cx).to_owned()))
            .collect();
        div()
            .id("floating-mono-rail")
            .role(Role::Navigation)
            .aria_label("Bots")
            .w(px(56.))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            // Puts the first mascot's center level with the header's.
            .pt(px(17.))
            .pb_3()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .on_mouse_down(MouseButton::Left, |_, window, _| drag(window))
            .children(roster.into_iter().map(|mono| {
                let id = mono.id.clone();
                let selected = id == self.selected;
                let state = states[&id].clone();
                div()
                    .id(SharedString::from(format!("floating-mono-{id}")))
                    .group("floating-mono-row")
                    .relative()
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .w(px(4.))
                                    .h(px(if selected { 20. } else { 8. }))
                                    .rounded_r_full()
                                    .bg(content(1.))
                                    .when(!selected, |d| {
                                        d.opacity(0.)
                                            .group_hover("floating-mono-row", |s| s.opacity(1.))
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("floating-mono-button-{id}")))
                            .role(Role::Button)
                            .aria_label(mono.label())
                            .size(px(32.))
                            .rounded_lg()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(!selected, |d| d.opacity(0.4).hover(|s| s.opacity(1.)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(avatar::avatar(&mono.mascot, mono.color, "idle", 28., false))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.selected != id {
                                    this.select(id.clone(), window, cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .right(px(10.))
                            .size(px(8.))
                            .rounded_full()
                            .border_1()
                            .border_color(shell_fill())
                            .bg(status_fill(&state, mono.color)),
                    )
            }))
            .child(
                div()
                    .id("floating-new-mono")
                    .role(Role::Button)
                    .aria_label("New bot")
                    .size(px(32.))
                    .flex_shrink_0()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.05))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .group("floating-new-mono")
                    .hover(|s| s.bg(content(0.1)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        icon("plus", 14.)
                            .text_color(content(0.6))
                            .group_hover("floating-new-mono", |s| s.text_color(content(1.))),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        // Shown here in place of the chat that asked, as in
                        // Tauri; the workspace keeps its own selection. New
                        // Bots start without projects, in their own workspace.
                        let id = this.owner.update(cx, |owner, cx| owner.create_floating(cx));
                        this.select(id, window, cx);
                    })),
            )
    }
    fn header(
        &self,
        mono: &Mono,
        state: &str,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_1()
            .pl_3()
            .pr_2()
            .py_2()
            .border_b_1()
            .border_color(content(0.08))
            .child(
                // Only the title strip drags: the action buttons stay clickable
                // on Windows, where drag is a window-control hit test.
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(36.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, window, _| drag(window))
                    .child(avatar::avatar(&mono.mascot, mono.color, state, 28., false))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .line_height(px(16.))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(mono.label()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(11.))
                                    .line_height(px(14.))
                                    .text_color(content(0.45))
                                    .child(
                                        div()
                                            .size(px(8.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .bg(status_fill(state, mono.color)),
                                    )
                                    .child(match mono.thread(mono.selected_thread()) {
                                        Some(thread) if !thread.is_main() => {
                                            div().min_w_0().truncate().child(format!(
                                                "{} · {}",
                                                thread.label(),
                                                status_label(state)
                                            ))
                                        }
                                        _ => div().child(status_label(state)),
                                    }),
                            ),
                    ),
            )
            .when(busy, |d| {
                d.child(
                    header_button("floating-stop", "Stop reply", "square")
                        .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                )
            })
            .child(
                header_button("floating-reveal", "Open in Native Code", "external-link").on_click(
                    cx.listener(|this, _, window, cx| {
                        let id = this.selected.clone();
                        let owner = this.owner.clone();
                        let parent = owner.read(cx).parent_window;
                        // As Tauri's reveal: the workspace takes the chat over,
                        // so this panel steps aside.
                        this.close(window, cx);
                        let app: &mut App = cx;
                        app.defer(move |cx| {
                            if let Some(parent) = parent {
                                let _ = parent.update(cx, |_, w, cx| {
                                    owner.update(cx, |m, cx| m.open(&id, w, cx));
                                    w.activate_window();
                                    cx.activate(true);
                                });
                            }
                        });
                    }),
                ),
            )
            .child(
                header_button("floating-close", "Close chat", "close")
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }
    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.owner.read(cx).selected_chat(&self.selected) {
            chat.update(cx, |v, cx| v.stop_if_busy(cx));
        }
    }
}
impl gpui::Render for Floating {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.window_configured {
            self.window_configured = true;
            crate::window_style::borderless_popup(window);
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let _ = this.update_in(cx, |_, window, _| {
                    crate::window_style::borderless_popup(window);
                });
            })
            .detach();
        }
        if self.activation.is_none() {
            self.activation = Some(cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    let owner = this.owner.clone();
                    let id = this.selected.clone();
                    cx.defer_in(window, move |_, _, cx| {
                        owner.update(cx, |owner, cx| owner.mark_seen(&id, cx));
                    });
                }
                cx.notify();
            }));
        }
        let shell = self.owner.read(cx).owner.clone();
        // Defer until this root releases its render lease; the shell snapshots
        // all floating selections together with its own visible panes.
        let app: &mut App = cx;
        app.defer(move |cx| {
            let _ = shell.update(cx, |shell, cx| shell.keep_visible_idle_agents(cx));
        });
        let key = self.owner.read(cx).selected_key(&self.selected);
        let selected_chat = self.owner.read(cx).selected_chat(&self.selected);
        if self.chat_observation.as_ref().map(|(id, _)| id) != Some(&key) {
            self.chat_observation = selected_chat
                .clone()
                .map(|chat| (key.clone(), cx.observe(&chat, |_, _, cx| cx.notify())));
        }
        if self.focus_on_open && self.focused.as_deref() != Some(&key) && selected_chat.is_some() {
            cx.defer_in(window, |this, window, cx| this.focus_chat(window, cx));
        }
        if window.is_window_active() && selected_chat.is_some() {
            let owner = self.owner.clone();
            let id = self.selected.clone();
            cx.defer_in(window, move |_, _, cx| {
                owner.update(cx, |owner, cx| owner.mark_seen(&id, cx));
            });
        }
        let owner = self.owner.read(cx);
        let chat = owner.selected_chat(&self.selected);
        let roster = owner.roster.monos.clone();
        let mono = owner.roster.get(&self.selected).cloned();
        let failure = owner.error.clone();
        let (state, busy) = chat.as_ref().map_or(("idle".to_owned(), false), |c| {
            let c = c.read(cx);
            (c.bot_state().to_owned(), c.busy)
        });
        let light = is_light();
        div()
            .id("floating-mono")
            .size_full()
            .rounded(px(14.))
            .overflow_hidden()
            .border_1()
            .border_color(content(if light { 0.14 } else { 0.12 }))
            .bg(shell_fill())
            .text_color(content(1.))
            .font_family(crate::fonts::UI)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.stop(cx);
                }
            }))
            .child(
                // The card's spread shadow: it shades the rail and the gaps
                // around the chat, never the chat itself.
                div()
                    .size_full()
                    .bg(black(if light { 0.05 } else { 0.28 }))
                    .flex()
                    .child(self.rail(roster, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .my(px(6.))
                            .mr(px(6.))
                            .rounded(px(10.))
                            .overflow_hidden()
                            .bg(floating_fill())
                            .when_some(mono.clone(), |d, mono| {
                                d.child(self.header(&mono, &state, busy, cx))
                            })
                            .map(|d| match (chat, mono) {
                                (Some(chat), Some(_)) => {
                                    d.child(div().flex_1().min_h_0().child(chat))
                                }
                                (_, mono) => d.child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .px_8()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap_4()
                                        .when_some(mono, |d, mono| {
                                            d.child(avatar::avatar(
                                                &mono.mascot,
                                                mono.color,
                                                "idle",
                                                48.,
                                                false,
                                            ))
                                        })
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .text_color(content(0.5))
                                                .text_center()
                                                .child(failure.unwrap_or_else(|| {
                                                    "Loading conversation…".into()
                                                })),
                                        ),
                                ),
                            }),
                    ),
            )
    }
}
impl Monos {
    pub(crate) fn visible_idle_sessions(&self, cx: &App) -> Vec<i64> {
        let mut ids = self
            .chat()
            .into_iter()
            .map(|chat| chat.read(cx).summary.id)
            .collect::<Vec<_>>();
        for window in &self.floating {
            if let Some(window) = window.downcast::<Floating>()
                && let Ok(view) = window.read(cx)
                && view.shown
                && let Some(chat) = self.selected_chat(&view.selected)
            {
                ids.push(chat.read(cx).summary.id);
            }
        }
        ids
    }
    /// Whether a shown floating chat for this Mono is the active window.
    pub(super) fn floating_active(&self, id: &str, cx: &mut App) -> bool {
        self.floating.iter().any(|window| {
            window.downcast::<Floating>().is_some_and(|w| {
                w.read(cx).is_ok_and(|v| v.shown && v.selected == id)
                    && w.is_active(cx) == Some(true)
            })
        })
    }
    /// A shown floating panel owns this Mono's chat. A conversation measures
    /// one viewport, so drawing it in two windows at once makes both relayout
    /// against each other every frame.
    pub(super) fn floating_shows(&self, id: &str, cx: &App) -> bool {
        self.floating.iter().any(|window| {
            window
                .downcast::<Floating>()
                .and_then(|w| w.read(cx).ok())
                .is_some_and(|v| v.shown && v.selected == id)
        })
    }
    /// Stands in for a chat that a floating panel is showing.
    pub(super) fn floating_placeholder(&self, mono: &Mono, cx: &mut Context<Self>) -> AnyElement {
        let id = mono.id.clone();
        div()
            .flex_1()
            .min_h_0()
            .px_8()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(avatar::avatar(&mono.mascot, mono.color, "idle", 48., false))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(content(0.5))
                    .text_center()
                    .child(format!("{} is open in a floating chat.", mono.label())),
            )
            .child(
                crate::settings::widgets::secondary_button(
                    "floating-show-here",
                    "Show here",
                    false,
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.hide_floating(&id, cx);
                    this.focus_active(window, cx);
                })),
            )
            .into_any_element()
    }
    /// Hide every panel showing this Mono, so the workspace can draw it.
    pub(super) fn hide_floating(&mut self, id: &str, cx: &mut Context<Self>) {
        for window in self.floating.clone() {
            if let Some(window) = window.downcast::<Floating>() {
                let _ = window.update(cx, |view, window, _| {
                    if view.shown && view.selected == id {
                        view.shown = false;
                        view.focused = None;
                        hide(window);
                    }
                });
            }
        }
        self.floating
            .retain(|window| window.read::<Floating, _, _>(&*cx, |_, _| ()).is_ok());
        self.changed(cx);
    }
    /// Tauri's floating `create`: add a Mono without opening it in the
    /// workspace, so the panel that asked can show it.
    pub(super) fn create_floating(&mut self, cx: &mut Context<Self>) -> String {
        let id = self.roster.create(Vec::new()).id.clone();
        self.save(cx);
        self.ensure_chat(&id, cx);
        self.changed(cx);
        id
    }
    /// Marks a Mono's loaded replies as seen, clearing its dock unread count.
    pub(super) fn mark_seen(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(chat) = self.selected_chat(id) else {
            return;
        };
        let count = chat.read(cx).mono_rows(cx).len();
        let Some(mono) = self.roster.get_mut(id) else {
            return;
        };
        let thread = mono.selected_thread().to_owned();
        let seen = mono.thread_seen_rows(&thread);
        // History still loading looks like zero rows; don't clear the mark.
        if count == 0 && seen > 0 {
            return;
        }
        if seen != count {
            mono.set_thread_seen_rows(&thread, count);
            if let Some(thread) = mono.thread_mut(&thread) {
                thread.unread = 0;
            }
            self.save(cx);
            self.changed(cx);
        }
    }
    /// Opens (or raises) a Mono's floating chat. `focus` is true for an
    /// explicit user action; false reveals the panel without taking focus
    /// from the current app. A dock send no longer opens the panel: it lands
    /// in the workspace conversation instead.
    pub(crate) fn open_floating(&mut self, id: String, focus: bool, cx: &mut Context<Self>) {
        if self.roster.get(&id).is_none() {
            return;
        }
        let key = self.selected_key(&id);
        self.ensure_chat(&key, cx);
        // A panel closed on Windows is destroyed; drop its stale handle.
        self.floating
            .retain(|window| window.read::<Floating, _, _>(&*cx, |_, _| ()).is_ok());
        // Bring back the panel already on this Mono, else reuse a hidden one.
        let mut hidden = None;
        let mut same = None;
        let mut shown = 0;
        for existing in &self.floating {
            let Some(existing) = existing.downcast::<Floating>() else {
                continue;
            };
            let Ok(view) = existing.read(cx) else {
                continue;
            };
            if view.shown {
                shown += 1;
                if view.selected == id {
                    same = Some(existing);
                    break;
                }
            } else if hidden.is_none() {
                hidden = Some(existing);
            }
        }
        if let Some(existing) = same {
            if focus {
                let app: &mut App = cx;
                app.defer(move |cx| {
                    let _ = existing.update(cx, |view, window, cx| {
                        view.focus_on_open = true;
                        view.focused = None;
                        window.activate_window();
                        cx.notify();
                    });
                });
                self.mark_seen(&id, cx);
            }
            cx.notify();
            return;
        }
        if let Some(existing) = hidden {
            let target = id.clone();
            let app: &mut App = cx;
            app.defer(move |cx| {
                let _ = existing.update(cx, |view, window, cx| {
                    view.shown = true;
                    view.focus_on_open = focus;
                    view.focused = None;
                    if view.selected != target {
                        view.selected = target.clone();
                        view.owner.update(cx, |owner, cx| {
                            let key = owner.selected_key(&target);
                            owner.ensure_chat(&key, cx)
                        });
                    }
                    if focus {
                        window.activate_window();
                    }
                    cx.notify();
                });
            });
            if focus {
                self.mark_seen(&id, cx);
            }
            self.changed(cx);
            return;
        }
        let owner = cx.entity();
        let display = cx.primary_display();
        let bounds = match &display {
            Some(display) => {
                let area = display.visible_bounds();
                let height = px(HEIGHT).min(area.size.height - px(2. * MARGIN));
                // Each further panel steps down and left, as Tauri's do.
                let offset = px((shown % 8) as f32 * 28.);
                Bounds {
                    origin: point(
                        area.origin.x + area.size.width - px(WIDTH + MARGIN) - offset,
                        area.origin.y + px(MARGIN) + offset,
                    ),
                    size: size(px(WIDTH), height),
                }
            }
            None => Bounds::centered(None, size(px(WIDTH), px(HEIGHT)), cx),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(400.), px(480.))),
            titlebar: None,
            kind: WindowKind::PopUp,
            focus,
            is_resizable: true,
            is_movable: true,
            is_minimizable: false,
            display_id: display.map(|d| d.id()),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            app_id: Some("ai.esagra.nativecode.chat".into()),
            ..Default::default()
        };
        // Opening a window draws its root immediately. Release the manager's
        // mutable lease before Floating reads it during that first draw.
        let app: &mut App = cx;
        app.defer(move |cx| {
            let window_owner = owner.clone();
            let result = cx.open_window(options, |window, cx| {
                #[cfg(all(target_os = "macos", not(test)))]
                crate::traffic_lights::floating_panel(window, true);
                #[cfg(any(not(target_os = "macos"), test))]
                let _ = window;
                cx.new(|cx| {
                    let observation = cx.observe(&window_owner, |_, _, cx| cx.notify());
                    Floating {
                        owner: window_owner,
                        selected: id,
                        shown: true,
                        focused: None,
                        focus_on_open: focus,
                        window_configured: false,
                        activation: None,
                        chat_observation: None,
                        _observe: observation,
                    }
                })
            });
            owner.update(cx, |owner, cx| {
                match result {
                    Ok(handle) => {
                        if focus {
                            let _ = handle.update(cx, |_, window, _| window.activate_window());
                        }
                        owner.floating.push(handle.into());
                    }
                    Err(e) => owner.error = Some(e.to_string()),
                }
                owner.changed(cx);
            });
        });
    }
    pub(super) fn open_workspace(&self, id: i64, window: &Window, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        let handle = window.window_handle();
        let app: &mut App = cx;
        app.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = owner.update(cx, |owner, cx| owner.open(id, window, cx));
            });
        });
    }
    pub(crate) fn move_rail_drag(&mut self, event: &gpui::MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some((_, start, over)) = &mut self.drag {
            if event.pressed_button != Some(MouseButton::Left) {
                self.finish_reorder(cx);
                return;
            }
            if (event.position - *start).magnitude() > 5. {
                self.skip_click = true;
                *over = self.rail_bounds.iter().find_map(|(id, s)| {
                    s.get()
                        .filter(|b| b.contains(&event.position))
                        .map(|_| id.clone())
                });
            }
        }
    }
}
