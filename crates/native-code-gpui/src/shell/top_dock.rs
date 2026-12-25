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
/// OpenBot-scale card: a soft, generous radius on a wider plate.
const DOCK_RADIUS: f32 = 28.;
const DOCK_MAX_WIDTH: f32 = 740.;
const DOCK_PILL_WIDTH: f32 = 460.;
/// The collapsed bubble's height; its radius is half of it, fully round.
const DOCK_PILL_HEIGHT: f32 = 56.;
/// The invisible strip at the top center that wakes an idle dock.
const DOCK_HOT_ZONE_HEIGHT: f32 = 12.;
/// Time the pointer must stay away before an idle dock hides again.
const DOCK_HIDE_DELAY_MS: u64 = 350;
/// Rows before the dock asks you to open the list.
const DOCK_THREADS: usize = 4;
/// OpenBot-scale metrics, shared by the views and the window's height
/// estimate: a tall clean header, touchable thread cards, large Bot chips
/// and a pill composer.
const DOCK_HEADER_HEIGHT: f32 = 56.;
const DOCK_THREAD_HEIGHT: f32 = 60.;
const DOCK_THREAD_GAP: f32 = 6.;
const DOCK_NEEDS_YOU_HEIGHT: f32 = 34.;
const DOCK_BOT_CHIP: f32 = 46.;
const DOCK_BOT_AVATAR: f32 = 36.;
/// Tailwind amber-400 and emerald-400, as the live agents card uses.
const AMBER: u32 = 0xfbbf24;
const EMERALD: u32 = 0x34d399;

/// One Bot's line in the dock: who it is and what it is doing right now.
#[derive(Clone)]
pub(crate) struct DockBot {
    pub(crate) id: String,
    pub(super) label: String,
    mascot: String,
    color: u32,
    /// The chat's `bot_state`, upgraded to `working` when a session it started
    /// is still busy.
    pub(crate) state: &'static str,
    /// Finished answers the user has not opened yet.
    unread: usize,
}

/// Whether a Bot state means "doing something you should see".
pub(super) fn bot_busy(state: &str) -> bool {
    matches!(state, "working" | "waiting" | "blocked" | "thinking")
}

/// The dock's word for a Bot state.
pub(crate) fn bot_word(state: &str) -> &'static str {
    match state {
        "thinking" => "Thinking",
        "working" => "Working",
        "waiting" => "Needs you",
        "blocked" => "Blocked",
        "done" => "Done",
        _ => "Idle",
    }
}

/// The dock's bot state color: the bot's own color under color palettes;
/// in the strictly monochrome default, luminance steps plus the semantic
/// amber for "needs you" — the bot's color stays on its avatar.
pub(crate) fn bot_state_color(state: &str, color: u32) -> Hsla {
    crate::status::bot_fill(state, color)
}

/// The header line: threads and Bots are counted separately, so a working Bot
/// never reads as a working thread.
fn dock_headline(
    threads_working: usize,
    bots_busy: usize,
    bots_unread: usize,
    bots_total: usize,
) -> String {
    let thread = |n: usize| format!("{n} thread{}", if n == 1 { "" } else { "s" });
    let bot = |n: usize| format!("{n} Bot{}", if n == 1 { "" } else { "s" });
    match (threads_working, bots_busy, bots_unread) {
        (0, 0, 0) if bots_total == 0 => "Nothing running".into(),
        (0, 0, 0) => "Bots ready".into(),
        (0, 0, n) => format!("{n} new Bot repl{}", if n == 1 { "y" } else { "ies" }),
        (t, 0, _) => format!("{} working", thread(t)),
        (0, b, _) => format!("{} working", bot(b)),
        (t, b, _) => format!("{} · {} working", thread(t), bot(b)),
    }
}

/// The pill's bold label: what is happening right now.
fn dock_pill_title(threads_working: usize, bots_busy: usize, bots_unread: usize) -> String {
    match (threads_working, bots_busy, bots_unread) {
        (t, _, _) if t > 0 => format!("{t} working"),
        (0, b, _) if b > 0 => {
            if b == 1 {
                "Bot working".into()
            } else {
                format!("{b} Bots working")
            }
        }
        (0, 0, u) if u > 0 => "Bot replied".into(),
        _ => "Bots".into(),
    }
}

/// The pill's quiet detail line: the work in progress and the Bot count.
fn dock_pill_detail(threads_working: usize, bots_busy: usize, bots_total: usize) -> String {
    let mut parts = Vec::new();
    if threads_working > 0 && bots_busy > 0 {
        parts.push(format!(
            "{bots_busy} Bot{} working",
            if bots_busy == 1 { "" } else { "s" }
        ));
    } else if threads_working > 0 {
        parts.push(format!(
            "{threads_working} thread{}",
            if threads_working == 1 { "" } else { "s" }
        ));
    }
    if bots_total > 0 {
        parts.push(format!(
            "{bots_total} bot{}",
            if bots_total == 1 { "" } else { "s" }
        ));
    }
    if parts.is_empty() {
        "Nothing running".into()
    } else {
        parts.join(" · ")
    }
}

/// The header's quiet second line: the Bots behind the headline, with the
/// unread replies when there are any. No chips, just legible text.
fn dock_subline(bots_total: usize, bots_unread: usize) -> Option<String> {
    if bots_total == 0 {
        return None;
    }
    let bots = format!("{bots_total} Bot{}", if bots_total == 1 { "" } else { "s" });
    Some(if bots_unread > 0 {
        format!(
            "{bots} · {bots_unread} new repl{}",
            if bots_unread == 1 { "y" } else { "ies" }
        )
    } else {
        bots
    })
}

/// The working dot on a thread card: a soft breath on the shared pulse
/// clock. Under reduced motion the clock leases nothing and the dot rests
/// as a solid, fully opaque mark.
fn dock_working_dot(id: i64, color: Hsla) -> AnyElement {
    crate::pulse::looping(
        ("top-dock-working", id as usize),
        std::time::Duration::from_millis(1_600),
        crate::pulse::Rate::Half,
        move |fraction| {
            let breath = 0.5 + 0.5 * (fraction * std::f32::consts::TAU).cos();
            div()
                .size(px(7.))
                .flex_shrink_0()
                .rounded_full()
                .bg(color.opacity(0.35 + 0.65 * breath))
                .shadow(vec![
                    BoxShadow::new(px(0.), px(0.), color.opacity(0.45 * breath))
                        .blur_radius(px(6.)),
                ])
                .into_any()
        },
    )
    .into_any()
}

/// The floating dock window's root view. It holds the quick composer and the
/// spinner marks; the live state is read from the Shell every frame.
struct DockDecor {
    labels: HashMap<String, String>,
    marks: HashMap<i64, AnyElement>,
}

/// What the open card draws, bundled so its renderer keeps a readable
/// argument list.
struct DockCardView<'a> {
    threads: &'a [LiveAgent],
    bots: &'a [DockBot],
    threads_working: usize,
    bots_busy: usize,
    bots_unread: usize,
    composer_focused: bool,
    /// Items waiting on the user across threads and Bots.
    needs_you: usize,
    width: f32,
}

pub(crate) struct TopDockView {
    owner: WeakEntity<Shell>,
    dock_input: Option<Entity<input::Input>>,
    dock_subscriptions: Vec<Subscription>,
    dock_focus: Vec<Subscription>,
    dock_bot: Option<String>,
    dock_tick: Option<Task<()>>,
    dock_next_change: u64,
    last_size: Option<Size<Pixels>>,
    hovered: bool,
    /// The pointer revealed the dock and its hide delay has not elapsed yet.
    /// Keeps the card on screen during the short grace period after leaving
    /// so moving across its edge does not make it flicker.
    linger: bool,
    hide_task: Option<Task<()>>,
    window_observed: bool,
    window_configured: bool,
    window_observations: Vec<Subscription>,
    _observe: Option<Subscription>,
    /// Working and unseen threads, refreshed outside render. Reading the
    /// session and transcript views here would make this window redraw on
    /// every streamed token; a plain snapshot keeps its only dependency Shell.
    threads: Vec<LiveAgent>,
    bots: Vec<DockBot>,
    needs_you: usize,
}

impl TopDockView {
    pub(crate) fn new(owner: WeakEntity<Shell>, cx: &mut Context<Self>) -> Self {
        let observe = owner.upgrade().map(|shell| {
            cx.observe(&shell, |this, _, cx| {
                this.refresh_live(cx);
                cx.notify()
            })
        });
        let mut view = Self {
            owner,
            dock_input: None,
            dock_subscriptions: Vec::new(),
            dock_focus: Vec::new(),
            dock_bot: None,
            dock_tick: None,
            dock_next_change: 1_000,
            last_size: None,
            hovered: false,
            linger: false,
            hide_task: None,
            window_observed: false,
            window_configured: false,
            window_observations: Vec::new(),
            _observe: observe,
            threads: Vec::new(),
            bots: Vec::new(),
            needs_you: 0,
        };
        view.refresh_live(cx);
        view
    }

    /// Refreshes the dock's plain snapshot from outside a draw, so this
    /// window does not subscribe to every session and transcript view.
    fn refresh_live(&mut self, cx: &mut Context<Self>) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let (threads, bots, needs_you) = {
            let shell = owner.read(cx);
            let threads = shell.live_agents(cx);
            let bots = if shell.workspace.preferences.monos {
                shell.dock_bots(cx)
            } else {
                Vec::new()
            };
            (threads, bots, shell.needs_you_count())
        };
        self.threads = threads;
        self.bots = bots;
        self.needs_you = needs_you;
        self.update_dock_next_change();
    }

    fn update_dock_next_change(&mut self) {
        let now = native_code_core::time::now_ms();
        self.dock_next_change = self
            .threads
            .iter()
            .filter(|t| !t.done)
            .filter_map(|t| t.started_at)
            .map(|at| super::live_agents::next_label_change(now.saturating_sub(at)))
            .min()
            .unwrap_or(1_000);
    }

    fn composer_focused(&self, window: &Window, cx: &App) -> bool {
        self.dock_input
            .as_ref()
            .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Pointer entered or left the dock window. Leaving an idle dock starts the
    /// short grace period before it shrinks back to the invisible hot zone.
    fn set_hovered(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.hovered == hovered {
            return;
        }
        self.hovered = hovered;
        if hovered {
            self.linger = true;
            self.hide_task = None;
        } else {
            // Keep the card up while the grace period runs. The timer clears
            // the linger flag; hover re-entry cancels it before it fires.
            self.schedule_hide(cx);
        }
        cx.notify();
    }

    fn schedule_hide(&mut self, cx: &mut Context<Self>) {
        self.hide_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(DOCK_HIDE_DELAY_MS))
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.hovered {
                    return;
                }
                this.linger = false;
                cx.notify();
            });
        }));
    }

    /// Wraps the dock in the window-level hover target. The same root is the
    /// invisible hot zone when the dock is hidden, so the window can stay alive
    /// and wake on pointer entry without stealing focus.
    fn dock_root(
        &mut self,
        child: Option<AnyElement>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let root = div()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .on_children_prepainted(move |bounds, window, _| {
                // The card sizes to its content; the window follows it so no
                // transparent dead band is left around or below the island.
                let Some(bounds) = bounds.first() else {
                    return;
                };
                let want = f32::from(bounds.size.height).round();
                let have = f32::from(window.viewport_size().height).round();
                if want > 0. && (want - have).abs() >= 1. {
                    window.resize(size(px(width), px(want)));
                }
            })
            .id("top-dock-root")
            .debug_selector(|| "top-dock-root".into())
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.set_hovered(*hovered, cx)));
        match child {
            Some(child) => root.child(child).into_any_element(),
            None => root.into_any_element(),
        }
    }

    /// Repaints the dock while a run is going, so its elapsed labels advance.
    fn tick_dock(&mut self, cx: &mut Context<Self>) {
        let running = self
            .threads
            .iter()
            .any(|t| !t.done && t.started_at.is_some());
        if !running {
            self.dock_tick = None;
            return;
        }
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
                let result = this.update(cx, |this, cx| {
                    this.refresh_live(cx);
                    if crate::pulse::app_active(cx) {
                        cx.notify();
                    }
                });
                if result.is_err() {
                    break;
                }
            }
        }));
    }

    /// The dock's single-line composer field and its subscriptions, created
    /// once the first Bot exists.
    fn ensure_dock_input(&mut self, cx: &mut Context<Self>) {
        if self.dock_input.is_some() {
            return;
        }
        let input = cx.new(|cx| {
            let mut input = input::Input::field("Message a Bot", "Ask a Bot…", content(0.42), cx);
            input.set_font_size(14.5);
            input.set_line_height(22.);
            input
        });
        let submitted = cx.subscribe(&input, |this, _, _: &input::Submitted, cx| {
            this.dock_submit(cx)
        });
        let changed = cx.subscribe(&input, |_, _, _: &input::Changed, cx| cx.notify());
        self.dock_input = Some(input);
        self.dock_subscriptions = vec![submitted, changed];
    }

    /// The collapsed island: brand, live counts, Bot faces and a way back in.
    fn dock_pill(
        &mut self,
        threads_working: usize,
        bots_busy: usize,
        bots_unread: usize,
        bots: &[DockBot],
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = self.owner.clone();
        let live = threads_working > 0 || bots_busy > 0 || bots_unread > 0;
        let avatars: Vec<AnyElement> = bots
            .iter()
            .take(4)
            .map(|bot| {
                div()
                    .relative()
                    .size(px(34.))
                    .child(
                        div()
                            .size_full()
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
                                26.,
                                false,
                            )),
                    )
                    .when(bot.unread > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-1.))
                                .right(px(-1.))
                                .size(px(9.))
                                .rounded_full()
                                .bg(accent_color())
                                .border_1()
                                .border_color(content(0.8)),
                        )
                    })
                    .into_any()
            })
            .collect();
        let mut row = div()
            .flex()
            .items_center()
            .gap_3()
            .h(px(DOCK_PILL_HEIGHT))
            .px_4();
        row = row
            .child(self.dock_brand(live))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.95))
                            .child(dock_pill_title(threads_working, bots_busy, bots_unread)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(content(0.45))
                            .child(dock_pill_detail(threads_working, bots_busy, bots.len())),
                    ),
            )
            .child(div().flex_1())
            .when(!avatars.is_empty(), |d| {
                d.child(div().flex().items_center().gap_1().children(avatars))
            })
            .child(
                div()
                    .size(px(32.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(content(0.07))
                    .border_1()
                    .border_color(content(0.06))
                    .child(icon("chevron-down", 15.).text_color(content(0.65))),
            );
        dock_surface(width, DOCK_PILL_HEIGHT / 2.)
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
        view: DockCardView<'_>,
        decor: &mut DockDecor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let DockCardView {
            threads,
            bots,
            threads_working,
            bots_busy,
            bots_unread,
            composer_focused,
            needs_you,
            width,
        } = view;
        let now = native_code_core::time::now_ms();
        let rows: Vec<AnyElement> = threads
            .iter()
            .take(DOCK_THREADS)
            .map(|thread| self.dock_thread(thread, now, decor, cx))
            .collect();
        let extra = threads.len().saturating_sub(DOCK_THREADS);
        let owner = self.owner.clone();
        let active = threads_working > 0 || bots_busy > 0;
        let header = div()
            .flex()
            .items_center()
            .gap_3()
            .h(px(DOCK_HEADER_HEIGHT))
            .pl_5()
            .pr_4()
            .child(
                // The title strip drags the dock; the buttons stay clickable.
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_3()
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        window.start_window_move();
                    })
                    .child(self.dock_brand(active || bots_unread > 0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.96))
                                    .child(dock_headline(
                                        threads_working,
                                        bots_busy,
                                        bots_unread,
                                        bots.len(),
                                    )),
                            )
                            .when_some(dock_subline(bots.len(), bots_unread), |d, subline| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(content(0.45))
                                        .child(subline),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .id("top-dock-collapse")
                    .flex_shrink_0()
                    .debug_selector(|| "top-dock-collapse".into())
                    .role(Role::Button)
                    .aria_label("Collapse the top dock")
                    .aria_expanded(true)
                    .cursor_pointer()
                    .size(px(32.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(content(0.05))
                    .border_1()
                    .border_color(content(0.06))
                    .hover(|s| s.bg(content(0.11)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        // The composer unmounts with the card; drop its
                        // focus so the pill does not keep the dock active
                        // with a hidden focus target.
                        window.blur(cx);
                        let _ = owner.update(cx, |shell, cx| shell.dock_set_collapsed(true, cx));
                        let _ = this;
                        cx.notify();
                    }))
                    .child(icon("chevron-up", 15.).text_color(content(0.6))),
            );
        let mut card = dock_surface(width, DOCK_RADIUS)
            .id("top-dock-card")
            .debug_selector(|| "top-dock-card".into())
            .role(Role::Group)
            .aria_label("Running work and Bots")
            .flex()
            .flex_col()
            .pt_1()
            .pb_3()
            .child(header);
        if needs_you > 0 {
            card = card.child(self.dock_needs_you(needs_you, cx));
        }
        if rows.is_empty() {
            card = card.child(
                div()
                    .px_5()
                    .py_2()
                    .text_size(px(12.5))
                    .text_color(content(0.42))
                    .child("Nothing is running"),
            );
        } else {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(DOCK_THREAD_GAP))
                    .pb_1()
                    .children(rows),
            );
        }
        if extra > 0 {
            card = card.child(
                div()
                    .px_5()
                    .pb_1()
                    .text_size(px(12.))
                    .text_color(content(0.4))
                    .child(format!("{extra} more running")),
            );
        }
        if !bots.is_empty() {
            card = card
                .child(
                    div()
                        .px_5()
                        .pt_2()
                        .pb_1()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.35))
                        .child("BOTS"),
                )
                .child(self.dock_bot_rail(bots, cx))
                .child(self.dock_composer(bots, composer_focused, cx));
        }
        card.into_any()
    }

    /// The way into "Needs you" while something waits on the user.
    fn dock_needs_you(&mut self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let owner = self.owner.clone();
        let label = if count == 1 {
            "1 thing needs you".to_owned()
        } else {
            format!("{count} things need you")
        };
        div()
            .id("top-dock-needs-you")
            .debug_selector(|| "top-dock-needs-you".into())
            .role(Role::Button)
            .aria_label(label.clone())
            .cursor_pointer()
            .mx_3()
            .mb_1()
            .px_3()
            .h(px(DOCK_NEEDS_YOU_HEIGHT))
            .flex()
            .items_center()
            .gap_2()
            .rounded_full()
            .bg(content(0.08))
            .hover(|s| s.bg(content(0.14)))
            .child(icon("alert-circle", 14.).text_color(status_warn()))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .text_color(content(0.9))
                    .child(label),
            )
            .child(icon("chevron-right", 13.).text_color(content(0.45)))
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                let _ = owner.update(cx, |shell, cx| shell.dock_open_needs_you(cx));
            }))
            .into_any_element()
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
        let owner_popup = self.owner.clone();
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
        // The state dot on the second line: a steady amber when the thread
        // needs approval, a soft breath while it works, nothing once done.
        let dot = if thread.needs_approval {
            Some(
                div()
                    .size(px(7.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(rgb(AMBER))
                    .shadow(vec![
                        BoxShadow::new(px(0.), px(0.), Hsla::from(rgb(AMBER)).opacity(0.5))
                            .blur_radius(px(6.)),
                    ])
                    .into_any(),
            )
        } else if !thread.done {
            Some(dock_working_dot(id, content(0.85)))
        } else {
            None
        };
        // The row's actions brighten as the row is hovered; the group name
        // is per thread so only the hovered row lights up.
        let actions_group = format!("top-dock-thread-actions-{id}");
        div()
            .id(("top-dock-thread", id as usize))
            .debug_selector(move || format!("top-dock-thread-{id}"))
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .group(actions_group.clone())
            .flex()
            .items_center()
            .gap_3()
            .h(px(DOCK_THREAD_HEIGHT))
            .px_3()
            .mx_3()
            .rounded(px(16.))
            .border_1()
            .border_color(content(0.05))
            .bg(content(0.03))
            .hover(|s| s.bg(content(0.075)).border_color(content(0.1)))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let _ = owner_row.update(cx, |shell, cx| shell.dock_open_thread(id, cx));
                let _ = this;
                cx.notify();
            }))
            .child(
                div()
                    .size(px(34.))
                    .flex_shrink_0()
                    .rounded(px(10.))
                    .bg(content(0.05))
                    .border_1()
                    .border_color(content(0.05))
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
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.96))
                            .child(thread.title.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .when_some(dot, |d, dot| d.child(dot))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(status_color)
                                    .child(format!("{project} · {}", thread.activity)),
                            ),
                    ),
            )
            .children(elapsed.map(|elapsed| {
                div()
                    .flex_shrink_0()
                    .h(px(24.))
                    .px_2p5()
                    .rounded_full()
                    .bg(content(0.05))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_features(crate::right_panel::tabular())
                            .text_color(content(0.5))
                            .child(elapsed),
                    )
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_1()
                    .opacity(0.55)
                    .group_hover(actions_group, |s| s.opacity(1.))
                    .when(!thread.done, |d| {
                        d.child(
                            div()
                                .id(("top-dock-stop", id as usize))
                                .debug_selector(move || format!("top-dock-stop-{id}"))
                                .role(Role::Button)
                                .aria_label(format!("Stop {}", thread.title))
                                .cursor_pointer()
                                .size(px(28.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .bg(content(0.06))
                                .hover(|s| s.bg(content(0.14)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let _ = owner_stop
                                        .update(cx, |shell, cx| shell.dock_stop_thread(id, cx));
                                    let _ = this;
                                    cx.notify();
                                }))
                                .child(crate::theme::icon("stop", 13.).text_color(content(0.7))),
                        )
                    })
                    .child(
                        div()
                            .id(("top-dock-popup", id as usize))
                            .debug_selector(move || format!("top-dock-popup-{id}"))
                            .role(Role::Button)
                            .aria_label(format!("Open {} in a floating window", thread.title))
                            .cursor_pointer()
                            .size(px(28.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(content(0.06))
                            .hover(|s| s.bg(accent_color().opacity(0.18)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let _ = owner_popup
                                    .update(cx, |shell, cx| shell.dock_open_thread_popup(id, cx));
                                let _ = this;
                                cx.notify();
                            }))
                            .child(icon("maximize-2", 13.).text_color(content(0.7))),
                    )
                    .child(
                        div()
                            .id(("top-dock-open", id as usize))
                            .debug_selector(move || format!("top-dock-open-{id}"))
                            .role(Role::Button)
                            .aria_label(format!("Open {}", thread.title))
                            .cursor_pointer()
                            .size(px(28.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(content(0.06))
                            .hover(|s| s.bg(content(0.14)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let _ = owner_open
                                    .update(cx, |shell, cx| shell.dock_open_thread(id, cx));
                                let _ = this;
                                cx.notify();
                            }))
                            .child(icon("chevron-right", 13.).text_color(content(0.7))),
                    ),
            )
            .into_any()
    }

    /// The Bot dock: large Bloub avatars with a live dot, unread badge and
    /// the name underneath; the selected Bot wears the accent ring.
    fn dock_bot_rail(&mut self, bots: &[DockBot], cx: &mut Context<Self>) -> AnyElement {
        let target = self.dock_target(bots);
        let chips: Vec<AnyElement> = bots
            .iter()
            .map(|bot| {
                let active = target.as_deref() == Some(bot.id.as_str());
                let id = bot.id.clone();
                let state_color = bot_state_color(bot.state, bot.color);
                let unread = bot.unread;
                let label = if unread == 0 {
                    format!("Message {}, {}", bot.label, bot_word(bot.state))
                } else {
                    format!(
                        "Message {}, {}, {unread} new {}",
                        bot.label,
                        bot_word(bot.state),
                        if unread == 1 { "reply" } else { "replies" }
                    )
                };
                div()
                    .id(SharedString::from(format!("top-dock-bot-{}", bot.id)))
                    .debug_selector({
                        let id = bot.id.clone();
                        move || format!("top-dock-bot-{id}")
                    })
                    .role(Role::Button)
                    .aria_label(label)
                    .aria_selected(active)
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1p5()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_dock_bot(&id, window, cx);
                    }))
                    .child(
                        div()
                            .relative()
                            .size(px(DOCK_BOT_CHIP))
                            .rounded_full()
                            .border_2()
                            .border_color(if active {
                                accent_color().opacity(0.85)
                            } else {
                                content(0.1)
                            })
                            .when(active, |d| {
                                d.bg(accent_color().opacity(0.12)).shadow(vec![
                                    BoxShadow::new(px(0.), px(0.), accent_color().opacity(0.38))
                                        .blur_radius(px(18.)),
                                ])
                            })
                            .when(!active, |d| {
                                d.bg(content(0.04))
                                    .hover(|s| s.bg(content(0.09)).border_color(content(0.22)))
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(crate::monos::avatar::avatar(
                                &bot.mascot,
                                bot.color,
                                bot.state,
                                DOCK_BOT_AVATAR,
                                false,
                            ))
                            .child(
                                div()
                                    .absolute()
                                    .right(px(0.))
                                    .bottom(px(0.))
                                    .size(px(11.))
                                    .rounded_full()
                                    .bg(state_color)
                                    .border_2()
                                    .border_color(content(0.75)),
                            )
                            .when(unread > 0, |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .top(px(-4.))
                                        .right(px(-5.))
                                        .h(px(18.))
                                        .min_w(px(18.))
                                        .px(px(5.))
                                        .rounded_full()
                                        .bg(accent_color())
                                        .border_1()
                                        .border_color(content(0.8))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(10.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(gpui::white())
                                        .child(if unread > 9 {
                                            "9+".to_string()
                                        } else {
                                            unread.to_string()
                                        }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(84.))
                            .truncate()
                            .text_size(px(11.5))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if active { content(0.95) } else { content(0.55) })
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
            .gap_4()
            .px_5()
            .pb_2()
            .children(chips)
            .into_any()
    }

    /// The quick message: a Bot target row with the large avatar, state and
    /// "Open chat", then the OpenBot pill field with a circular send button
    /// that turns into a stop while the Bot is generating.
    fn dock_composer(
        &mut self,
        bots: &[DockBot],
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_dock_input(cx);
        let target = self.dock_target(bots);
        let Some(bot) = target
            .as_ref()
            .and_then(|id| bots.iter().find(|b| &b.id == id))
        else {
            return div().into_any_element();
        };
        let label = bot.label.clone();
        let bot_id = bot.id.clone();
        let state = bot.state;
        let color = bot.color;
        let unread = bot.unread;
        let input = self.dock_input.clone().expect("the dock's composer");
        input.update(cx, |input, cx| {
            input.set_placeholder(format!("Ask {label}…"), cx);
        });
        let has_text = !input.read(cx).content.trim().is_empty();
        let state_color = bot_state_color(state, color);
        // Stop replaces send only while the Bot is actively generating;
        // "waiting" and "blocked" need the user, not a cancel.
        let generating = matches!(state, "working" | "thinking");
        let owner_chat = self.owner.clone();
        let open_chat = div()
            .id("top-dock-open-chat")
            .debug_selector(|| "top-dock-open-chat".into())
            .role(Role::Button)
            .aria_label(format!("Open {label} chat"))
            .cursor_pointer()
            .flex_shrink_0()
            .h(px(28.))
            .px_3()
            .rounded_full()
            .border_1()
            .border_color(content(0.08))
            .bg(content(0.04))
            .flex()
            .items_center()
            .gap_1p5()
            .hover(|s| {
                s.bg(accent_color().opacity(0.16))
                    .border_color(accent_color().opacity(0.4))
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                let _ = owner_chat.update(cx, |shell, cx| shell.dock_open_bot_chat(&bot_id, cx));
                let _ = this;
                cx.notify();
            }))
            .child(icon("message-square", 12.).text_color(content(0.65)))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.78))
                    .child("Open chat"),
            );
        let target_row = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(34.))
            .px_1()
            .child(
                div()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.35))
                    .child("TO"),
            )
            .child(
                div()
                    .size(px(30.))
                    .flex_shrink_0()
                    .rounded_full()
                    .border_1()
                    .border_color(state_color.opacity(0.5))
                    .bg(content(0.05))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::monos::avatar::avatar(
                        &bot.mascot,
                        color,
                        state,
                        22.,
                        false,
                    )),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.92))
                    .child(label.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(state_color)
                    .child(bot_word(state)),
            )
            .when(unread > 0, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .h(px(20.))
                        .px_2()
                        .rounded_full()
                        .bg(accent_color().opacity(0.16))
                        .border_1()
                        .border_color(accent_color().opacity(0.3))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(accent_color())
                                .child(if unread > 9 {
                                    "9+ new".to_string()
                                } else {
                                    format!("{unread} new")
                                }),
                        ),
                )
            })
            .child(div().flex_1())
            .child(open_chat);
        let owner_stop = self.owner.clone();
        let stop_id = bot.id.clone();
        let action = if generating {
            div()
                .id("top-dock-stop-bot")
                .debug_selector(|| "top-dock-stop-bot".into())
                .role(Role::Button)
                .aria_label(format!("Stop {label}"))
                .cursor_pointer()
                .flex_shrink_0()
                .size(px(38.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(content(0.1))
                .border_1()
                .border_color(content(0.16))
                .hover(|s| s.bg(content(0.18)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let _ = owner_stop.update(cx, |shell, cx| shell.dock_stop_bot(&stop_id, cx));
                    let _ = this;
                    cx.notify();
                }))
                .child(icon("stop", 14.).text_color(content(0.9)))
        } else {
            div()
                .id("top-dock-send")
                .debug_selector(|| "top-dock-send".into())
                .role(Role::Button)
                .aria_label(format!("Send to {label}"))
                .cursor_pointer()
                .flex_shrink_0()
                .size(px(38.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .when(has_text, |d| {
                    d.bg(accent_color())
                        .shadow(vec![
                            BoxShadow::new(px(0.), px(2.), accent_color().opacity(0.35))
                                .blur_radius(px(12.)),
                        ])
                        .hover(|s| s.opacity(0.9))
                })
                .when(!has_text, |d| {
                    d.bg(content(0.06)).border_1().border_color(content(0.06))
                })
                .on_click(cx.listener(|this, _, _, cx| this.dock_submit(cx)))
                .child(icon("arrow-up", 17.).text_color(if has_text {
                    gpui::white()
                } else {
                    content(0.3)
                }))
        };
        div()
            .id("top-dock-composer")
            .debug_selector(|| "top-dock-composer".into())
            .mx_4()
            .mb_1()
            .flex()
            .flex_col()
            .gap_2()
            .p(px(8.))
            .rounded(px(22.))
            .border_1()
            .border_color(if focused {
                accent_color().opacity(0.6)
            } else {
                accent_color().opacity(0.16)
            })
            .bg(content(0.04))
            .shadow(vec![
                BoxShadow::new(
                    px(0.),
                    px(if focused { 2. } else { 1. }),
                    accent_color().opacity(if focused { 0.2 } else { 0.08 }),
                )
                .blur_radius(px(if focused { 30. } else { 18. })),
            ])
            .hover(|s| s.border_color(accent_color().opacity(0.32)))
            .child(target_row)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(46.))
                    .pl_4()
                    .pr_1()
                    .child(div().flex_1().min_w_0().child(input))
                    .child(action),
            )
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
            .size(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .child(gpui::img("native-code.png").size(px(24.)))
            .when(live, |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(1.))
                        .bottom(px(1.))
                        .size(px(8.))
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
        gpui::frame_stats::count("render:topdock");
        let Some(owner) = self.owner.upgrade() else {
            return div().into_any_element();
        };
        let (threads, bots, prefs, mut decor, needs_you) = {
            let shell = owner.read(cx);
            let threads = self.threads.clone();
            let bots = self.bots.clone();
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
                DockDecor { labels, marks },
                self.needs_you,
            )
        };
        if !prefs.top_dock {
            return div().into_any_element();
        }
        if !self.window_configured {
            self.window_configured = true;
            crate::window_style::non_activating_popup(window);
            // DWM applies the popup outline asynchronously after the first
            // present; clear it once more after the frame settles.
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let _ = this.update_in(cx, |_, window, _| {
                    crate::window_style::non_activating_popup(window);
                });
            })
            .detach();
        }
        if !self.window_observed {
            self.window_observed = true;
            self.window_observations
                .push(cx.observe_window_activation(window, |_, _, cx| cx.notify()));
        }
        let threads_working = threads.iter().filter(|t| !t.done).count();
        let bots_busy = bots.iter().filter(|b| bot_busy(b.state)).count();
        let bots_unread: usize = bots.iter().map(|b| b.unread).sum();
        let active_work = threads_working + bots_busy;
        self.tick_dock(cx);
        if !bots.is_empty() {
            self.ensure_dock_input(cx);
            if self.dock_focus.is_empty() {
                let input = self.dock_input.clone().expect("the dock's composer");
                let focus = input.read(cx).focus_handle(cx);
                self.dock_focus = vec![
                    cx.on_focus(&focus, window, |_, _, cx| cx.notify()),
                    cx.on_blur(&focus, window, |_, _, cx| cx.notify()),
                ];
            }
        }
        // The composer only exists in the expanded card with at least one Bot;
        // a stale FocusHandle after collapsing or removing Bots must not keep
        // the dock awake or active.
        let composer_focused =
            !prefs.top_dock_collapsed && !bots.is_empty() && self.composer_focused(window, cx);
        let display = cx.primary_display();
        let area_width = display
            .as_ref()
            .map(|d| d.visible_bounds().size.width)
            .unwrap_or(px(DOCK_MAX_WIDTH));
        let width = f32::from((area_width - px(DOCK_GAP * 2.)).max(px(300.))).min(DOCK_MAX_WIDTH);
        let visible = dock_content_visible(
            active_work,
            prefs.top_dock_autohide,
            self.hovered || self.linger,
            window.is_window_active() && composer_focused,
        );
        if !visible {
            // Hiding an active dock (for example after clicking collapse while
            // its composer had focus) must not leave the invisible hot zone
            // owning keyboard focus: hand it back to the workspace if it is
            // on screen.
            if window.is_window_active()
                && !composer_focused
                && let Some(main) = self
                    .owner
                    .upgrade()
                    .and_then(|owner| owner.read(cx).window_handle)
            {
                let app: &mut App = cx;
                app.defer(move |cx| {
                    let _ = main.update(cx, |_, window, _| {
                        if window.is_visible() {
                            window.activate_window();
                        }
                    });
                });
            }
            let desired = size(px(width), px(DOCK_HOT_ZONE_HEIGHT));
            if self.last_size != Some(desired) {
                window.resize(desired);
                self.last_size = Some(desired);
            }
            return self.dock_root(None, width, cx);
        }
        let rows = threads.len().min(DOCK_THREADS);
        let extra = threads.len().saturating_sub(DOCK_THREADS);
        let height = if prefs.top_dock_collapsed {
            DOCK_PILL_HEIGHT
        } else {
            // First-frame estimate at the OpenBot scale; `dock_root`
            // re-measures the real content on prepaint and resizes the
            // window to it, so this only needs to be close.
            let bot_rows = bots.len().div_ceil(6).max(1) as f32;
            let mut h = 4. + DOCK_HEADER_HEIGHT;
            if needs_you > 0 {
                h += DOCK_NEEDS_YOU_HEIGHT + 4.;
            }
            h += if rows == 0 {
                35.
            } else {
                rows as f32 * DOCK_THREAD_HEIGHT
                    + rows.saturating_sub(1) as f32 * DOCK_THREAD_GAP
                    + 4.
            };
            if extra > 0 {
                h += 22.;
            }
            if !bots.is_empty() {
                h += 28. + bot_rows * 69. + 8. + 108.;
            }
            h += 12.;
            h
        };
        let desired = size(px(width), px(height));
        if self.last_size != Some(desired) {
            window.resize(desired);
            self.last_size = Some(desired);
        }
        let card = if prefs.top_dock_collapsed {
            self.dock_pill(
                threads_working,
                bots_busy,
                bots_unread,
                &bots,
                DOCK_PILL_WIDTH.min(width),
                cx,
            )
        } else {
            self.dock_card(
                DockCardView {
                    threads: &threads,
                    bots: &bots,
                    threads_working,
                    bots_busy,
                    bots_unread,
                    composer_focused,
                    needs_you,
                    width,
                },
                &mut decor,
                cx,
            )
        };
        self.dock_root(Some(card), width, cx)
    }
}

impl Shell {
    /// Screenshots' fixture: two threads mid-turn and a few Bots, so the dock's
    /// working states can be captured without a live provider.
    #[cfg(debug_assertions)]
    pub(crate) fn seed_dock_fixture(&mut self, cx: &mut Context<Self>) {
        let mut busy: Vec<i64> = self
            .order
            .iter()
            .copied()
            .filter(|id| {
                self.session_summaries
                    .get(id)
                    .is_some_and(|s| s.title.starts_with("Dock "))
            })
            .collect();
        if busy.is_empty() {
            busy = self.order.iter().copied().take(2).collect();
        }
        for id in busy {
            if self.ensure_session(id, cx).is_some() {
                self.sessions[&id].update(cx, |view, cx| {
                    view.busy = true;
                    cx.notify();
                });
            }
        }
        if let Some(monos) = self.monos.clone() {
            monos.update(cx, |monos, cx| monos.seed_fixture(cx));
        }
        self.workspace.preferences.top_dock_autohide = false;
        self.workspace.preferences.top_dock_collapsed = false;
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
            DOCK_PILL_HEIGHT
        } else {
            340.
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
            let result = cx.open_window(options, |window, cx| {
                // Mark the window non-activating before its first frame so a
                // click on the dock cannot steal focus from the workspace.
                crate::window_style::non_activating_popup(window);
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

    /// Stop a Bot's running turn from the dock composer's stop button.
    pub(super) fn dock_stop_bot(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(monos) = self.monos.clone() else {
            return;
        };
        monos.update(cx, |monos, cx| monos.stop_bot(id, cx));
        cx.notify();
    }

    /// Send a quick message to a Bot from the dock, then land in its
    /// conversation so the message and its answer stream live in view.
    pub(crate) fn dock_send_bot(
        &mut self,
        target: &str,
        text: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(monos) = self.monos.clone() else {
            return Err("No Bot to message yet".into());
        };
        monos.update(cx, |monos, cx| monos.dock_send(target, text, cx))?;
        self.dock_land_bot(target, cx);
        Ok(())
    }

    /// Bring the main window forward and open a Bot's conversation, the way
    /// `dock_open_thread` does for a plain thread.
    pub(super) fn dock_land_bot(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(handle) = self.window_handle else {
            return;
        };
        let entity = cx.entity();
        let id = id.to_owned();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                #[cfg(windows)]
                crate::tray::show(window);
                entity.update(cx, |shell, cx| {
                    if let Some(monos) = shell.monos.clone() {
                        monos.update(cx, |monos, cx| monos.open(&id, window, cx));
                    }
                    shell.invalidate_chrome(cx);
                    shell.window_visible = true;
                    cx.notify();
                });
            });
        });
    }

    /// Open (or raise) a Bot's floating conversation from the dock.
    pub(super) fn dock_open_bot_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(monos) = self.monos.clone() else {
            return;
        };
        monos.update(cx, |monos, cx| monos.open_floating(id.to_owned(), true, cx));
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
    pub(crate) fn dock_bots(&self, cx: &App) -> Vec<DockBot> {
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
                // While a chat is still loading, a queued message already
                // means the Bot is working; a failed one does not.
                let state = if monos.bot_loaded(&mono.id) {
                    monos.bot_state_of(&mono.id, cx)
                } else if mono.outbox.iter().any(|message| message.error.is_none()) {
                    "working"
                } else {
                    "idle"
                };
                let busy = views
                    .iter()
                    .any(|view| view.busy && mono.launches.iter().any(|l| l.session_id == view.id));
                let state = match state {
                    "idle" if busy => "working",
                    state => state,
                };
                let unread = monos.mono_unread(mono, cx);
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
            // Layered elevation for the larger OpenBot card: a wide ambient
            // shadow plus a tight contact one, over the hairline border.
            BoxShadow::new(px(0.), px(24.), rgba(0x00000040).into())
                .blur_radius(px(56.))
                .spread_radius(px(-16.)),
            BoxShadow::new(px(0.), px(6.), rgba(0x00000026).into())
                .blur_radius(px(16.))
                .spread_radius(px(-6.)),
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
                        // Neutral deep plate: no blue tint in the
                        // monochrome default (the wash above follows the
                        // theme's brand tokens).
                        rgba(0x0d0d0df2).into()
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
        assert_eq!(dock_headline(0, 0, 0, 0), "Nothing running");
        assert_eq!(dock_headline(2, 0, 0, 3), "2 threads working");
        assert_eq!(dock_headline(0, 1, 0, 3), "1 Bot working");
        assert_eq!(dock_headline(0, 2, 0, 3), "2 Bots working");
        assert_eq!(dock_headline(1, 1, 0, 3), "1 thread · 1 Bot working");
        assert_eq!(dock_headline(0, 0, 0, 3), "Bots ready");
        assert_eq!(dock_headline(0, 0, 1, 3), "1 new Bot reply");
        assert_eq!(dock_headline(0, 0, 2, 3), "2 new Bot replies");

        assert_eq!(dock_pill_title(0, 0, 0), "Bots");
        assert_eq!(dock_pill_title(2, 0, 0), "2 working");
        assert_eq!(dock_pill_title(0, 1, 0), "Bot working");
        assert_eq!(dock_pill_title(0, 2, 0), "2 Bots working");
        assert_eq!(dock_pill_title(0, 0, 1), "Bot replied");

        assert_eq!(dock_pill_detail(0, 0, 0), "Nothing running");
        assert_eq!(dock_pill_detail(0, 0, 3), "3 bots");
        assert_eq!(dock_pill_detail(2, 0, 3), "2 threads · 3 bots");
        assert_eq!(dock_pill_detail(2, 1, 3), "1 Bot working · 3 bots");
        assert_eq!(dock_pill_detail(0, 1, 3), "3 bots");
    }

    #[test]
    fn a_working_bot_is_never_reported_as_a_working_thread() {
        let headline = dock_headline(0, 1, 0, 3);
        assert_eq!(headline, "1 Bot working");
        assert!(!headline.contains("thread"));
        let pill = dock_pill_title(0, 1, 0);
        assert_eq!(pill, "Bot working");
        assert!(!pill.contains("working thread"));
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

    #[test]
    fn the_header_subline_counts_bots_and_unread() {
        assert_eq!(dock_subline(0, 0), None);
        assert_eq!(dock_subline(1, 0).as_deref(), Some("1 Bot"));
        assert_eq!(dock_subline(3, 0).as_deref(), Some("3 Bots"));
        assert_eq!(dock_subline(2, 1).as_deref(), Some("2 Bots · 1 new reply"));
        assert_eq!(
            dock_subline(2, 3).as_deref(),
            Some("2 Bots · 3 new replies")
        );
    }

    #[test]
    fn the_openbot_scale_keeps_its_metrics_coherent() {
        // The redesigned dock's scale, pinned so a stray edit cannot shrink
        // the card back to the old compact metrics. The helper keeps the
        // assertions off const-folded expressions
        // (clippy::assertions_on_constants).
        fn within(value: f32, low: f32, high: f32) -> bool {
            value >= low && value <= high
        }
        assert!(within(DOCK_MAX_WIDTH, 720., 760.));
        assert!(within(DOCK_RADIUS, 26., 32.));
        assert!(within(DOCK_HEADER_HEIGHT, 52., 60.));
        assert!(within(DOCK_THREAD_HEIGHT, 56., 64.));
        assert!(within(DOCK_BOT_AVATAR, 36., 40.));
        assert!(within(DOCK_BOT_CHIP, DOCK_BOT_AVATAR + 1., 60.));
        // The pill is a fully round bubble: its radius is half its height.
        assert!(within(DOCK_PILL_HEIGHT, 52., 64.));
        assert!(within(DOCK_PILL_WIDTH, DOCK_PILL_HEIGHT * 4., 600.));
        // The hot zone, hide delay and row cap are unchanged behavior.
        assert_eq!(DOCK_HOT_ZONE_HEIGHT, 12.);
        assert_eq!(DOCK_HIDE_DELAY_MS, 350);
        assert_eq!(DOCK_THREADS, 4);
    }

    #[gpui::test]
    fn a_bots_chat_is_not_a_thread_and_keeps_its_own_unread(cx: &mut gpui::TestAppContext) {
        use crate::shell::tests::window;
        let (window, first, _) = window(cx);
        window
            .update(cx, |shell, _, cx| {
                shell.sessions[&first].update(cx, |view, cx| {
                    view.busy = true;
                    cx.notify();
                });
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                assert_eq!(shell.live_agents(cx).len(), 1);
            })
            .unwrap();
        // Register a Bot whose chat is that session and load it through Monos.
        let mono_id = window
            .update(cx, |shell, _, cx| {
                let session = shell.sessions[&first].read(cx).summary.id;
                let id = shell.mono_manager().update(cx, |monos, _| {
                    let id = monos.roster.create(Vec::new()).id.clone();
                    let mono = monos.roster.get_mut(&id).unwrap();
                    mono.name = "Atlas".into();
                    mono.session_id = Some(session);
                    monos.roster.hidden_sessions.push(session);
                    id
                });
                let _ = shell
                    .mono_manager()
                    .update(cx, |monos, cx| monos.pane_chat(&id, cx));
                id
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                // The Bot's own chat belongs to its Bot state, not the thread
                // list, so the dock never reports it as a working thread.
                assert!(shell.live_agents(cx).is_empty());
                let chat = shell
                    .mono_manager()
                    .read(cx)
                    .open_chat(&mono_id)
                    .expect("the Bot chat loaded");
                chat.update(cx, |view, cx| {
                    view.busy = true;
                    cx.notify();
                });
                let bots = shell.dock_bots(cx);
                assert_eq!(bots.len(), 1);
                assert_eq!(bots[0].label, "Atlas");
                assert_eq!(bots[0].state, "working");
                assert_eq!(bots[0].unread, 1, "the assistant row stays unread");
                assert_eq!(dock_headline(0, 1, 0, 1), "1 Bot working");
            })
            .unwrap();
    }

    #[gpui::test]
    fn the_composer_stop_button_ends_the_bots_turn(cx: &mut gpui::TestAppContext) {
        use crate::shell::tests::window;
        let (window, first, _) = window(cx);
        // Register a Bot whose chat is that session and load it through Monos.
        let mono_id = window
            .update(cx, |shell, _, cx| {
                let session = shell.sessions[&first].read(cx).summary.id;
                let id = shell.mono_manager().update(cx, |monos, _| {
                    let id = monos.roster.create(Vec::new()).id.clone();
                    let mono = monos.roster.get_mut(&id).unwrap();
                    mono.name = "Atlas".into();
                    mono.session_id = Some(session);
                    monos.roster.hidden_sessions.push(session);
                    id
                });
                let _ = shell
                    .mono_manager()
                    .update(cx, |monos, cx| monos.pane_chat(&id, cx));
                id
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |shell, _, cx| {
                let chat = shell
                    .mono_manager()
                    .read(cx)
                    .open_chat(&mono_id)
                    .expect("the Bot chat loaded");
                chat.update(cx, |view, cx| {
                    view.busy = true;
                    cx.notify();
                });
                assert!(chat.read(cx).busy);
                // The composer's circular button turns into stop while the
                // Bot generates; the Shell hand-off ends the turn.
                shell.dock_stop_bot(&mono_id, cx);
                assert!(!chat.read(cx).busy, "the dock's stop ends the Bot's turn");
                // Stopping an idle Bot is a no-op, never a panic.
                shell.dock_stop_bot(&mono_id, cx);
                assert!(!chat.read(cx).busy);
            })
            .unwrap();
    }
}
