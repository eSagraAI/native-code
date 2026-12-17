//! The top dock: the work running right now, and the Bots to talk to, in a
//! floating strip above every window on the desktop.
//!
//! It is its own always-on-top window (`WindowKind::PopUp`), not an overlay
//! inside the workspace, so the dock stays visible while Native Code is hidden
//! or another app has focus. It reads the same live agents the sidebar's card
//! does; threads are opened, stopped and watched from the dock, and Bots answer
//! a quick composer without leaving the current app.
use super::live_agents::LiveAgent;
use super::*;
use gpui::{
    Corners, Div, Hsla, Size, Task, WeakEntity, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, point, size,
};

/// Space between the title bar and the card, and from the window's edges.
const DOCK_GAP: f32 = 8.;
const DOCK_RADIUS: f32 = 20.;
const DOCK_MAX_WIDTH: f32 = 640.;
const DOCK_PILL_WIDTH: f32 = 420.;
/// The invisible strip at the top center that wakes an idle dock.
const DOCK_HOT_ZONE_HEIGHT: f32 = 12.;
/// Time the pointer must stay away before an idle dock hides again.
const DOCK_HIDE_DELAY_MS: u64 = 350;
/// Rows before the dock asks you to open the list.
const DOCK_THREADS: usize = 4;
/// Tailwind amber-400 and emerald-400, as the live agents card uses.
const AMBER: u32 = 0xfbbf24;
const EMERALD: u32 = 0x34d399;

/// One Bot's line in the dock: who it is and what it is doing right now.
#[derive(Clone)]
pub(super) struct DockBot {
    pub(super) id: String,
    pub(super) label: String,
    mascot: String,
    color: u32,
    /// The chat's `bot_state`, upgraded to `working` when a session it started
    /// is still busy.
    pub(super) state: &'static str,
    /// Finished answers the user has not opened yet.
    unread: usize,
}

/// Whether a Bot state means "doing something you should see".
pub(super) fn bot_busy(state: &str) -> bool {
    matches!(state, "working" | "waiting" | "blocked" | "thinking")
}

/// The dock's word for a Bot state.
fn bot_word(state: &str) -> &'static str {
    match state {
        "thinking" => "Thinking",
        "working" => "Working",
        "waiting" => "Needs you",
        "blocked" => "Blocked",
        "done" => "Done",
        _ => "Idle",
    }
}

/// The floating dock window's root view. It holds the quick composer and the
/// spinner marks; the live state is read from the Shell every frame.
struct DockDecor {
    labels: HashMap<String, String>,
    marks: HashMap<i64, AnyElement>,
}

pub(crate) struct TopDockView {
    owner: WeakEntity<Shell>,
    dock_input: Option<Entity<input::Input>>,
    dock_subscriptions: Vec<Subscription>,
    dock_bot: Option<String>,
    dock_tick: Option<Task<()>>,
    dock_next_change: u64,
    last_size: Option<Size<Pixels>>,
    hovered: bool,
    hide_task: Option<Task<()>>,
    window_observed: bool,
    window_configured: bool,
    window_observations: Vec<Subscription>,
    _observe: Option<Subscription>,
}

impl TopDockView {
    pub(crate) fn new(owner: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        let observe = owner
            .upgrade()
            .map(|shell| cx.observe(&shell, |_, _, cx| cx.notify()));
        Self {
            owner,
            dock_input: None,
            dock_subscriptions: Vec::new(),
            dock_bot: None,
            dock_tick: None,
            dock_next_change: 1_000,
            last_size: None,
            hovered: false,
            hide_task: None,
            window_observed: false,
            window_configured: false,
            window_observations: Vec::new(),
            _observe: observe,
        }
    }

    fn composer_focused(&self, window: &Window, cx: &App) -> bool {
        self.dock_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Pointer entered or left the dock window. Leaving an idle dock starts the
    /// short grace period before it shrinks back to the invisible hot zone.
    fn set_hovered(&mut self, hovered: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.hovered == hovered {
            return;
        }
        self.hovered = hovered;
        if hovered {
            self.hide_task = None;
        } else if !(window.is_window_active() && self.composer_focused(window, cx)) {
            self.schedule_hide(cx);
        }
        cx.notify();
    }

    fn schedule_hide(&mut self, cx: &mut Context<Self>) {
        self.hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(DOCK_HIDE_DELAY_MS))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.hovered || (window.is_window_active() && this.composer_focused(window, cx))
                {
                    return;
                }
                cx.notify();
            });
        }));
    }

    /// Wraps the dock in the window-level hover target. The same root is the
    /// invisible hot zone when the dock is hidden, so the window can stay alive
    /// and wake on pointer entry without stealing focus.
    fn dock_root(&mut self, child: Option<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let root = div()
            .id("top-dock-root")
            .debug_selector(|| "top-dock-root".into())
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                this.set_hovered(*hovered, window, cx)
            }));
        match child {
            Some(child) => root.child(child).into_any_element(),
            None => root.into_any_element(),
        }
    }

    /// Repaints the dock while a run is going, so its elapsed labels advance.
    fn tick_dock(&mut self, threads: &[LiveAgent], cx: &mut Context<Self>) {
        let running = threads.iter().any(|t| !t.done && t.started_at.is_some());
        if !running {
            self.dock_tick = None;
            return;
        }
        let now = native_code_core::time::now_ms();
        self.dock_next_change = threads
            .iter()
            .filter(|t| !t.done)
            .filter_map(|t| t.started_at)
            .map(|at| super::live_agents::next_label_change(now.saturating_sub(at)))
            .min()
            .unwrap_or(1_000);
        if self.dock_tick.is_some() {
            return;
        }
        self.dock_tick = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |this, _| this.dock_next_change) else {
                    break;
                };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(wait.max(120)))
                    .await;
                if this
                    .update(cx, |_, cx| {
                        if crate::pulse::app_active(cx) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// The collapsed island: brand, live counts, Bot faces and a way back in.
    fn dock_pill(
        &mut self,
        working: usize,
        bots: &[DockBot],
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = self.owner.clone();
        let avatars: Vec<AnyElement> = bots
            .iter()
            .take(3)
            .map(|bot| {
                div()
                    .size(px(26.))
                    .rounded_full()
                    .border_1()
                    .border_color(content(0.12))
                    .bg(content(0.06))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::monos::avatar::avatar(
                        &bot.mascot,
                        bot.color,
                        bot.state,
                        18.,
                        false,
                    ))
                    .into_any()
            })
            .collect();
        let mut row = div().flex().items_center().gap_3().h(px(46.)).px_3();
        row = row
            .child(self.dock_brand(working > 0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child(if working > 0 {
                                format!("{working} working")
                            } else {
                                "Bots".to_string()
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(content(0.45))
                            .child(dock_summary(working, bots.len())),
                    ),
            )
            .child(div().flex_1())
            .when(!avatars.is_empty(), |d| {
                d.child(div().flex().items_center().gap_1().children(avatars))
            })
            .child(
                div()
                    .size(px(30.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(content(0.07))
                    .border_1()
                    .border_color(content(0.06))
                    .child(icon("chevron-down", 14.).text_color(content(0.65))),
            );
        dock_surface(width, 23.)
            .id("top-dock-pill")
            .debug_selector(|| "top-dock-pill".into())
            .role(Role::Button)
            .aria_label("Open the top dock")
            .aria_expanded(false)
            .cursor_pointer()
            .hover(|s| s.bg(content(0.035)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let _ = owner.update(cx, |shell, cx| shell.dock_set_collapsed(false, cx));
                let _ = this;
                cx.notify();
            }))
            .child(row)
            .into_any()
    }

    /// The open card: what is running, the Bots, and the quick message.
    fn dock_card(
        &mut self,
        threads: &[LiveAgent],
        bots: &[DockBot],
        working: usize,
        width: f32,
        decor: &mut DockDecor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = native_code_core::time::now_ms();
        let rows: Vec<AnyElement> = threads
            .iter()
            .take(DOCK_THREADS)
            .map(|thread| self.dock_thread(thread, now, decor, cx))
            .collect();
        let extra = threads.len().saturating_sub(DOCK_THREADS);
        let owner = self.owner.clone();
        let header =
            div()
                .flex()
                .items_center()
                .gap_3()
                .h(px(48.))
                .px_4()
                .on_mouse_down(MouseButton::Left, |_, window, _| {
                    window.start_window_move();
                })
                .child(self.dock_brand(working > 0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(0.35))
                                .child("NATIVE CODE"),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(content(0.95))
                                .child(if working > 0 {
                                    format!(
                                        "{working} thread{} working",
                                        if working == 1 { "" } else { "s" }
                                    )
                                } else {
                                    "Bots ready".to_string()
                                }),
                        ),
                )
                .when(working > 0, |d| {
                    d.child(
                        div()
                            .h(px(24.))
                            .px_2()
                            .rounded_full()
                            .border_1()
                            .border_color(accent_color().opacity(0.35))
                            .bg(accent_color().opacity(0.1))
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(div().size(px(6.)).rounded_full().bg(accent_color()).shadow(
                                vec![
                                    BoxShadow::new(px(0.), px(0.), accent_color().opacity(0.8))
                                        .blur_radius(px(8.)),
                                ],
                            ))
                            .child(
                                div()
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.75))
                                    .child("LIVE"),
                            ),
                    )
                })
                .child(
                    div()
                        .id("top-dock-collapse")
                        .debug_selector(|| "top-dock-collapse".into())
                        .role(Role::Button)
                        .aria_label("Collapse the top dock")
                        .aria_expanded(true)
                        .cursor_pointer()
                        .size(px(28.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(content(0.05))
                        .border_1()
                        .border_color(content(0.06))
                        .hover(|s| s.bg(content(0.11)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            let _ =
                                owner.update(cx, |shell, cx| shell.dock_set_collapsed(true, cx));
                            let _ = this;
                            cx.notify();
                        }))
                        .child(icon("chevron-up", 14.).text_color(content(0.6))),
                );
        let mut card = dock_surface(width, DOCK_RADIUS)
            .id("top-dock-card")
            .debug_selector(|| "top-dock-card".into())
            .role(Role::Group)
            .aria_label("Running work and Bots")
            .flex()
            .flex_col()
            .pt_2()
            .pb_2()
            .child(header);
        if rows.is_empty() {
            card = card.child(
                div()
                    .px_4()
                    .py_1()
                    .text_size(px(11.))
                    .text_color(content(0.42))
                    .child("Nothing is running"),
            );
        } else {
            card = card.child(div().flex().flex_col().gap_1().pb_1().children(rows));
        }
        if extra > 0 {
            card = card.child(
                div()
                    .px_4()
                    .pb_1()
                    .text_size(px(10.5))
                    .text_color(content(0.4))
                    .child(format!("{extra} more running")),
            );
        }
        if !bots.is_empty() {
            card = card
                .child(
                    div()
                        .px_4()
                        .pt_1()
                        .pb_1()
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.35))
                        .child("BOTS"),
                )
                .child(self.dock_bot_rail(bots, cx))
                .child(self.dock_composer(bots, cx));
        }
        card.into_any()
    }

    /// The thread rows: title, project and status, with open and stop.
    fn dock_thread(
        &mut self,
        thread: &LiveAgent,
        now: u64,
        decor: &mut DockDecor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = thread.id;
        let project = decor
            .labels
            .get(&thread.cwd)
            .cloned()
            .unwrap_or_else(|| thread.cwd.clone());
        let elapsed = if thread.done {
            thread.duration_ms.map(super::live_agents::live_elapsed)
        } else {
            thread
                .started_at
                .map(|at| super::live_agents::live_elapsed(now.saturating_sub(at)))
        };
        let owner_row = self.owner.clone();
        let owner_open = self.owner.clone();
        let owner_stop = self.owner.clone();
        let status_color: Hsla = if thread.needs_approval {
            rgb(AMBER).into()
        } else if thread.done {
            rgb(EMERALD).into()
        } else {
            content(0.5)
        };
        let label = [
            Some(thread.title.clone()),
            Some(project.clone()),
            Some(thread.activity.clone()),
            elapsed.clone(),
        ]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
        div()
            .id(("top-dock-thread", id as usize))
            .debug_selector(move || format!("top-dock-thread-{id}"))
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .group(SharedString::from(format!("top-dock-row-{id}")))
            .flex()
            .items_center()
            .gap_2()
            .h(px(42.))
            .px_2()
            .mx_2()
            .rounded(px(10.))
            .border_1()
            .border_color(content(0.04))
            .bg(content(0.025))
            .hover(|s| s.bg(content(0.065)).border_color(content(0.08)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let _ = owner_row.update(cx, |shell, cx| shell.dock_open_thread(id, cx));
                let _ = this;
                cx.notify();
            }))
            .child(
                div()
                    .size(px(24.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(decor.marks.remove(&id)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.94))
                            .child(thread.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(status_color)
                            .child(format!("{project} · {}", thread.activity)),
                    ),
            )
            .children(elapsed.map(|elapsed| {
                div()
                    .flex_shrink_0()
                    .h(px(22.))
                    .px_2()
                    .rounded_full()
                    .bg(content(0.05))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(content(0.45))
                            .child(elapsed),
                    )
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .opacity(0.)
                    .group_hover(SharedString::from(format!("top-dock-row-{id}")), |s| {
                        s.opacity(1.)
                    })
                    .when(!thread.done, |d| {
                        d.child(
                            div()
                                .id(("top-dock-stop", id as usize))
                                .debug_selector(move || format!("top-dock-stop-{id}"))
                                .role(Role::Button)
                                .aria_label(format!("Stop {}", thread.title))
                                .cursor_pointer()
                                .size(px(24.))
                                .rounded(px(7.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(content(0.05))
                                .hover(|s| s.bg(content(0.12)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let _ = owner_stop
                                        .update(cx, |shell, cx| shell.dock_stop_thread(id, cx));
                                    let _ = this;
                                    cx.notify();
                                }))
                                .child(crate::theme::icon("stop", 12.).text_color(content(0.65))),
                        )
                    })
                    .child(
                        div()
                            .id(("top-dock-open", id as usize))
                            .debug_selector(move || format!("top-dock-open-{id}"))
                            .role(Role::Button)
                            .aria_label(format!("Open {}", thread.title))
                            .cursor_pointer()
                            .size(px(24.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(content(0.05))
                            .hover(|s| s.bg(content(0.12)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let _ = owner_open
                                    .update(cx, |shell, cx| shell.dock_open_thread(id, cx));
                                let _ = this;
                                cx.notify();
                            }))
                            .child(icon("chevron-right", 12.).text_color(content(0.65))),
                    ),
            )
            .into_any()
    }

    /// The Bot dock: round avatars with a live dot, like an app dock.
    fn dock_bot_rail(&mut self, bots: &[DockBot], cx: &mut Context<Self>) -> AnyElement {
        let target = self.dock_target(bots);
        let chips: Vec<AnyElement> = bots
            .iter()
            .map(|bot| {
                let active = target.as_deref() == Some(bot.id.as_str());
                let id = bot.id.clone();
                let state_color: Hsla = if bot.unread > 0 || bot_busy(bot.state) {
                    rgb(bot.color).into()
                } else {
                    content(0.3)
                };
                div()
                    .id(SharedString::from(format!("top-dock-bot-{}", bot.id)))
                    .debug_selector({
                        let id = bot.id.clone();
                        move || format!("top-dock-bot-{id}")
                    })
                    .role(Role::Button)
                    .aria_label(format!("Message {}, {}", bot.label, bot_word(bot.state)))
                    .aria_selected(active)
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_dock_bot(&id, window, cx);
                    }))
                    .child(
                        div()
                            .relative()
                            .size(px(36.))
                            .rounded_full()
                            .border_1()
                            .border_color(if active {
                                accent_color().opacity(0.7)
                            } else {
                                content(0.1)
                            })
                            .when(active, |d| {
                                d.bg(accent_color().opacity(0.12)).shadow(vec![
                                    BoxShadow::new(px(0.), px(0.), accent_color().opacity(0.35))
                                        .blur_radius(px(14.)),
                                ])
                            })
                            .when(!active, |d| {
                                d.bg(content(0.04))
                                    .hover(|s| s.bg(content(0.09)).border_color(content(0.2)))
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(crate::monos::avatar::avatar(
                                &bot.mascot,
                                bot.color,
                                bot.state,
                                24.,
                                false,
                            ))
                            .child(
                                div()
                                    .absolute()
                                    .right(px(0.))
                                    .bottom(px(0.))
                                    .size(px(9.))
                                    .rounded_full()
                                    .bg(state_color)
                                    .border_2()
                                    .border_color(content(0.75)),
                            ),
                    )
                    .child(
                        div()
                            .max_w(px(72.))
                            .truncate()
                            .text_size(px(10.))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if active { content(0.95) } else { content(0.5) })
                            .child(bot.label.clone()),
                    )
                    .into_any()
            })
            .collect();
        div()
            .id("top-dock-bots")
            .flex()
            .flex_wrap()
            .items_start()
            .gap_3()
            .px_4()
            .pb_1()
            .children(chips)
            .into_any()
    }

    /// The quick message: one line, sent to the Bot the chips point at.
    fn dock_composer(&mut self, bots: &[DockBot], cx: &mut Context<Self>) -> AnyElement {
        let target = self.dock_target(bots);
        let label = target
            .as_ref()
            .and_then(|id| bots.iter().find(|b| &b.id == id))
            .map(|bot| bot.label.clone())
            .unwrap_or_else(|| "a Bot".into());
        if self.dock_input.is_none() {
            let input = cx.new(|cx| {
                let mut input =
                    input::Input::field("Message a Bot", "Message a Bot…", content(0.35), cx);
                input.set_font_size(13.);
                input
            });
            let subscription = cx.subscribe(&input, |this, _, _: &input::Submitted, cx| {
                this.dock_submit(cx)
            });
            self.dock_input = Some(input);
            self.dock_subscriptions = vec![subscription];
        }
        let input = self.dock_input.clone().expect("the dock's composer");
        input.update(cx, |input, cx| {
            input.set_placeholder(format!("Message {label}…"), cx);
        });
        let send = div()
            .id("top-dock-send")
            .debug_selector(|| "top-dock-send".into())
            .role(Role::Button)
            .aria_label(format!("Send to {label}"))
            .cursor_pointer()
            .size(px(28.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .bg(accent_color())
            .hover(|s| s.opacity(0.9))
            .on_click(cx.listener(|this, _, _, cx| this.dock_submit(cx)))
            .child(icon("arrow-up", 14.).text_color(gpui::white()));
        div()
            .id("top-dock-composer")
            .debug_selector(|| "top-dock-composer".into())
            .mx_3()
            .mb_1()
            .flex()
            .items_center()
            .gap_2()
            .h(px(46.))
            .px_2()
            .rounded(px(14.))
            .border_1()
            .border_color(accent_color().opacity(0.3))
            .bg(content(0.04))
            .shadow(vec![
                BoxShadow::new(px(0.), px(0.), accent_color().opacity(0.16)).blur_radius(px(22.)),
            ])
            .hover(|s| s.border_color(accent_color().opacity(0.55)))
            .child(icon("message-square", 15.).text_color(content(0.4)))
            .child(div().flex_1().min_w_0().child(input))
            .child(send)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    window.activate_window();
                    if let Some(input) = this.dock_input.clone() {
                        window.focus(&input.read(cx).focus_handle(cx), cx);
                    }
                    cx.notify();
                }),
            )
            .into_any()
    }

    /// The Native Code mark with a small live dot while work is running.
    fn dock_brand(&self, live: bool) -> AnyElement {
        let color = if live { accent_color() } else { content(0.35) };
        div()
            .relative()
            .flex_shrink_0()
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .child(gpui::img("native-code.png").size(px(20.)))
            .when(live, |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(1.))
                        .bottom(px(1.))
                        .size(px(7.))
                        .rounded_full()
                        .bg(color)
                        .border_1()
                        .border_color(content(0.6))
                        .shadow(vec![
                            BoxShadow::new(px(0.), px(0.), color.opacity(0.7)).blur_radius(px(10.)),
                        ]),
                )
            })
            .into_any()
    }

    /// A chip: aim the composer at this Bot and go straight to typing.
    fn pick_dock_bot(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.dock_bot = Some(id.to_owned());
        window.activate_window();
        if let Some(input) = self.dock_input.clone() {
            window.focus(&input.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The Bot the composer points at: the chosen one, or the first busy one.
    fn dock_target(&self, bots: &[DockBot]) -> Option<String> {
        if let Some(id) = &self.dock_bot
            && bots.iter().any(|b| &b.id == id)
        {
            return Some(id.clone());
        }
        bots.iter()
            .find(|b| bot_busy(b.state))
            .or_else(|| bots.first())
            .map(|b| b.id.clone())
    }

    /// Enter in the dock's composer: hand the text to the chosen Bot's thread.
    fn dock_submit(&mut self, cx: &mut Context<Self>) {
        let Some(input) = self.dock_input.clone() else {
            return;
        };
        let Some(text) = input.update(cx, |input, cx| input.take(cx)) else {
            return;
        };
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let bots = {
            let shell = owner.read(cx);
            shell.dock_bots(cx)
        };
        let Some(target) = self.dock_target(&bots) else {
            return;
        };
        let result = owner.update(cx, |shell, cx| {
            shell.dock_send_bot(&target, text.clone(), cx)
        });
        if result.is_err() {
            input.update(cx, |input, cx| input.set_text(text, cx));
        }
        cx.notify();
    }
}

impl Render for TopDockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div().into_any_element();
        };
        let (threads, bots, prefs, active, mono_active, mut decor) = {
            let shell = owner.read(cx);
            let threads = shell.live_agents(cx);
            let bots = if shell.workspace.preferences.monos {
                shell.dock_bots(cx)
            } else {
                Vec::new()
            };
            let labels: HashMap<String, String> = threads
                .iter()
                .map(|thread| (thread.cwd.clone(), shell.project_label(&thread.cwd)))
                .collect();
            let marks: HashMap<i64, AnyElement> = threads
                .iter()
                .filter(|thread| !thread.done)
                .map(|thread| {
                    let appearance = shell.appearance(&thread.cwd);
                    (
                        thread.id,
                        crate::project_settings::header_project_icon(&appearance, &thread.cwd),
                    )
                })
                .collect();
            (
                threads,
                bots,
                shell.workspace.preferences.clone(),
                shell.workspace.active,
                shell.mono_active(cx),
                DockDecor { labels, marks },
            )
        };
        if !prefs.top_dock {
            return div().into_any_element();
        }
        if !self.window_configured {
            self.window_configured = true;
            #[cfg(windows)]
            {
                hide_dock_window_border(window);
                // DWM applies the popup outline asynchronously after the
                // first present; hide it once more after the frame settles.
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(150))
                        .await;
                    let _ = this.update_in(cx, |_, window, _| {
                        hide_dock_window_border(window);
                    });
                })
                .detach();
            }
        }
        if !self.window_observed {
            self.window_observed = true;
            self.window_observations
                .push(cx.observe_window_activation(window, |_, _, cx| cx.notify()));
        }
        let working = threads.iter().filter(|t| !t.done).count()
            + bots.iter().filter(|b| bot_busy(b.state)).count();
        self.tick_dock(&threads, cx);
        if !bots.is_empty() && self.dock_input.is_none() {
            let input = cx.new(|cx| {
                let mut input =
                    input::Input::field("Message a Bot", "Message a Bot…", content(0.35), cx);
                input.set_font_size(13.);
                input
            });
            let subscription = cx.subscribe(&input, |this, _, _: &input::Submitted, cx| {
                this.dock_submit(cx)
            });
            self.dock_input = Some(input);
            self.dock_subscriptions = vec![subscription];
        }
        let display = cx.primary_display();
        let area_width = display
            .as_ref()
            .map(|d| d.visible_bounds().size.width)
            .unwrap_or(px(DOCK_MAX_WIDTH));
        let width = f32::from((area_width - px(DOCK_GAP * 2.)).max(px(300.))).min(DOCK_MAX_WIDTH);
        let visible = dock_content_visible(
            working,
            prefs.top_dock_autohide,
            self.hovered,
            window.is_window_active() && self.composer_focused(window, cx),
        );
        if !visible {
            let desired = size(px(width), px(DOCK_HOT_ZONE_HEIGHT));
            if self.last_size != Some(desired) {
                window.resize(desired);
                self.last_size = Some(desired);
            }
            return self.dock_root(None, cx);
        }
        let rows = threads.len().min(DOCK_THREADS);
        let extra = threads.len().saturating_sub(DOCK_THREADS);
        let height = if prefs.top_dock_collapsed {
            46.
        } else {
            let bot_rows = bots.len().div_ceil(5).max(1) as f32;
            let mut h = 8. + 48. + 6.;
            h += if rows == 0 {
                28.
            } else {
                rows as f32 * 44. + rows.saturating_sub(1) as f32 * 6. + 6.
            };
            if extra > 0 {
                h += 20.;
            }
            if !bots.is_empty() {
                h += 16. + 8. + bot_rows * 58. + 52.;
            }
            h += 4.;
            h
        };
        let desired = size(px(width), px(height));
        if self.last_size != Some(desired) {
            window.resize(desired);
            self.last_size = Some(desired);
        }
        let card = if prefs.top_dock_collapsed {
            self.dock_pill(working, &bots, DOCK_PILL_WIDTH.min(width), cx)
        } else {
            self.dock_card(&threads, &bots, working, width, &mut decor, cx)
        };
        let _ = (active, mono_active);
        self.dock_root(Some(card), cx)
    }
}

impl Shell {
    /// Screenshots' fixture: two threads mid-turn and a few Bots, so the dock's
    /// working states can be captured without a live provider.
    #[cfg(debug_assertions)]
    pub(crate) fn seed_dock_fixture(&mut self, cx: &mut Context<Self>) {
        let busy: Vec<i64> = self.order.iter().copied().take(2).collect();
        for id in busy {
            if let Some(view) = self.sessions.get(&id) {
                view.update(cx, |view, cx| {
                    view.busy = true;
                    cx.notify();
                });
            }
        }
        if let Some(monos) = self.monos.clone() {
            monos.update(cx, |monos, cx| monos.seed_fixture(cx));
        }
        self.workspace.preferences.top_dock_autohide = false;
        cx.notify();
    }

    /// The floating dock's window, opened while the preference is on and
    /// removed when it turns off. It never takes focus when it opens.
    pub(super) fn sync_top_dock(&mut self, window: &Window, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let prefs = self.workspace.preferences.clone();
        let threads = self.live_agents(cx);
        let bots = if prefs.monos {
            self.dock_bots(cx)
        } else {
            Vec::new()
        };
        self.publish_tray(&threads, &bots, window, cx);
        let working = threads.iter().filter(|t| !t.done).count()
            + bots.iter().filter(|b| bot_busy(b.state)).count();
        let show = prefs.top_dock;
        if !show {
            if let Some(handle) = self.dock_window.take() {
                let app: &mut App = cx;
                app.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                });
            }
            return;
        }
        if let Some(handle) = self.dock_window {
            if handle
                .update(cx, |_, window, _| window.is_visible())
                .is_ok()
            {
                return;
            }
            self.dock_window = None;
        }
        if self.dock_opening {
            return;
        }
        self.dock_opening = true;
        let display = cx.primary_display();
        let area = display.as_ref().map(|d| d.visible_bounds());
        let width = area
            .map(|a| {
                f32::from((a.size.width - px(DOCK_GAP * 2.)).max(px(300.))).min(DOCK_MAX_WIDTH)
            })
            .unwrap_or(DOCK_MAX_WIDTH);
        let initial_height = if prefs.top_dock_autohide && working == 0 {
            DOCK_HOT_ZONE_HEIGHT
        } else if prefs.top_dock_collapsed {
            46.
        } else {
            270.
        };
        let bounds = match area {
            Some(area) => Bounds {
                origin: point(
                    area.origin.x + (area.size.width - px(width)) / 2.,
                    area.origin.y + px(DOCK_GAP),
                ),
                size: size(px(width), px(initial_height)),
            },
            None => Bounds::centered(None, size(px(width), px(initial_height)), cx),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            kind: WindowKind::PopUp,
            is_resizable: false,
            is_movable: true,
            window_min_size: Some(size(px(300.), px(DOCK_HOT_ZONE_HEIGHT))),
            display_id: display.map(|d| d.id()),
            window_background: WindowBackgroundAppearance::Transparent,
            app_id: Some("ai.esagra.nativecode.dock".into()),
            ..Default::default()
        };
        let owner = cx.entity().downgrade();
        let app: &mut App = cx;
        app.defer(move |cx| {
            let owner_for_view = owner.clone();
            let result = cx.open_window(options, |_, cx| {
                cx.new(|cx| TopDockView::new(owner_for_view, cx))
            });
            let _ = owner.update(cx, |shell, cx| {
                shell.dock_opening = false;
                shell.dock_window = result.ok();
                cx.notify();
            });
        });
    }

    /// Re-applies the dock window lifecycle after a preference change. Runs on
    /// the main window so it has the `Window` `sync_top_dock` needs.
    pub(super) fn sync_top_dock_deferred(&mut self, cx: &mut Context<Self>) {
        if cx.is_test() {
            return;
        }
        let Some(handle) = self.window_handle else {
            return;
        };
        let entity = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                entity.update(cx, |shell, cx| shell.sync_top_dock(window, cx));
            });
        });
    }

    /// Bring the main window forward and open a thread from the dock.
    pub(super) fn dock_open_thread(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(handle) = self.window_handle else {
            return;
        };
        let entity = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                #[cfg(windows)]
                crate::tray::show(window);
                entity.update(cx, |shell, cx| {
                    shell.selected_sessions.clear();
                    shell.selection_anchor = Some(id);
                    shell.open(id, window, cx);
                    shell.invalidate_chrome(cx);
                    shell.window_visible = true;
                    cx.notify();
                });
            });
        });
    }

    /// Stop a thread from its dock row.
    pub(super) fn dock_stop_thread(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(view) = self.sessions.get(&id).cloned() {
            view.update(cx, |view, cx| view.stop_if_busy(cx));
        }
        cx.notify();
    }

    /// Send a quick message to a Bot from the dock.
    pub(super) fn dock_send_bot(
        &mut self,
        target: &str,
        text: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(monos) = self.monos.clone() else {
            return Err("No Bot to message yet".into());
        };
        monos.update(cx, |monos, cx| monos.dock_send(target, text, cx))
    }

    /// Collapse or open the dock, and remember it.
    pub(super) fn dock_set_collapsed(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        if self.workspace.preferences.top_dock_collapsed != collapsed {
            self.workspace.preferences.top_dock_collapsed = collapsed;
            self.persist(cx);
        }
        cx.notify();
    }

    /// The Bots the dock lists: their own chat's state, upgraded when a session
    /// the Bot started is still running, as its dashboard does.
    pub(super) fn dock_bots(&self, cx: &App) -> Vec<DockBot> {
        let Some(monos) = &self.monos else {
            return Vec::new();
        };
        let monos = monos.read(cx);
        // Launch bookkeeping walks every session; skip it for Bots that never
        // started one.
        let views = if monos
            .roster
            .monos
            .iter()
            .any(|mono| !mono.launches.is_empty())
        {
            self.mono_session_views(cx)
        } else {
            Vec::new()
        };
        monos
            .roster
            .monos
            .iter()
            .map(|mono| {
                let chat = monos.open_chat(&mono.id);
                let state = chat
                    .as_ref()
                    .map(|chat| chat.read(cx).bot_state())
                    .unwrap_or("idle");
                let busy = views
                    .iter()
                    .any(|view| view.busy && mono.launches.iter().any(|l| l.session_id == view.id));
                let state = match state {
                    "idle" if busy => "working",
                    state => state,
                };
                let unread = chat
                    .as_ref()
                    .map(|chat| {
                        chat.read(cx)
                            .mono_rows(cx)
                            .iter()
                            .skip(mono.seen_rows)
                            .filter(|row| {
                                row.role == "assistant" && row.first && !row.text.trim().is_empty()
                            })
                            .count()
                    })
                    .unwrap_or(0);
                DockBot {
                    id: mono.id.clone(),
                    label: mono.label(),
                    mascot: mono.mascot.clone(),
                    color: mono.color,
                    state,
                    unread,
                }
            })
            .collect()
    }
}

/// Windows 11 outlines overlapped windows with a DWM border; the dock is a
/// transparent popup, so that outline would frame the empty hot zone and the
/// centered pill. Ask DWM not to draw it.
#[cfg(windows)]
fn hide_dock_window_border(window: &Window) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DwmSetWindowAttribute,
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return false;
    };
    let hwnd = HWND(raw.hwnd.get() as *mut core::ffi::c_void);
    let color = DWMWA_COLOR_NONE;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &color as *const _ as *const _,
            std::mem::size_of_val(&color) as u32,
        )
        .is_ok()
    }
}

/// Whether the dock should show its card/pill instead of the invisible hot
/// zone. While work is running or auto-hide is off it stays on screen; when
/// idle it wakes for pointer hover or while its composer is focused.
fn dock_content_visible(
    working: usize,
    autohide: bool,
    hovered: bool,
    composer_focused: bool,
) -> bool {
    !autohide || working > 0 || hovered || composer_focused
}

/// "2 working · 3 bots", the one line the pill and the header share.
fn dock_summary(working: usize, bots: usize) -> String {
    let mut parts = Vec::new();
    if working > 0 {
        parts.push(format!("{working} working",));
    }
    if bots > 0 {
        parts.push(format!("{bots} bot{}", if bots == 1 { "" } else { "s" }));
    }
    if parts.is_empty() {
        return "Nothing running".into();
    }
    parts.join(" · ")
}

/// The dock's plate: a frosted card with the popovers' shadow, radius and
/// hairline border so it belongs to the same family.
fn dock_surface(width: f32, radius: f32) -> Div {
    let light = crate::theme::is_light();
    div()
        .relative()
        .w(px(width))
        .overflow_hidden()
        .rounded(px(radius))
        .shadow(vec![
            BoxShadow::new(px(0.), px(18.), rgba(0x0000003d).into())
                .blur_radius(px(42.))
                .spread_radius(px(-12.)),
            BoxShadow::new(px(0.), px(4.), rgba(0x00000024).into())
                .blur_radius(px(12.))
                .spread_radius(px(-4.)),
        ])
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    // The dock is its own transparent window, so it cannot
                    // borrow the app window's backdrop blur: paint a deep
                    // translucent plate of its own first.
                    let base: Hsla = if light {
                        rgba(0xfffffff5).into()
                    } else {
                        rgba(0x0d1118f2).into()
                    };
                    window.paint_quad(
                        gpui::fill(bounds, base).corner_radii(Corners::all(px(radius))),
                    );
                    window.paint_quad(
                        gpui::fill(
                            bounds,
                            gpui::linear_gradient(
                                135.,
                                gpui::linear_color_stop(
                                    crate::theme::brand_cyan(if light { 0.07 } else { 0.12 }),
                                    0.,
                                ),
                                gpui::linear_color_stop(
                                    crate::theme::brand_azure(if light { 0.03 } else { 0.04 }),
                                    1.,
                                ),
                            ),
                        )
                        .corner_radii(Corners::all(px(radius))),
                    );
                },
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .border_1()
                .border_color(content(if light { 0.12 } else { 0.14 })),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left(px(24.))
                .right(px(24.))
                .h(px(1.))
                .bg(content(if light { 0.25 } else { 0.12 })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_what_is_running() {
        assert_eq!(dock_summary(0, 0), "Nothing running");
        assert_eq!(dock_summary(2, 3), "2 working · 3 bots");
        assert_eq!(dock_summary(1, 0), "1 working");
        assert_eq!(dock_summary(0, 1), "1 bot");
    }

    #[test]
    fn busy_states_are_the_ones_worth_showing() {
        assert!(bot_busy("working"));
        assert!(bot_busy("waiting"));
        assert!(!bot_busy("idle"));
        assert!(!bot_busy("done"));
    }

    #[test]
    fn an_idle_autohidden_dock_wakes_on_hover_or_focus() {
        assert!(!dock_content_visible(0, true, false, false));
        assert!(dock_content_visible(0, true, true, false));
        assert!(dock_content_visible(0, true, false, true));
        assert!(dock_content_visible(1, true, false, false));
        assert!(dock_content_visible(0, false, false, false));
    }
}
