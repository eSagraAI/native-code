//! Ask the screen: a frozen, DPI-aware, multi-monitor capture overlay opened
//! by a system-wide shortcut. The user drags a region (resizable/redoable),
//! optionally adds a short note, picks a thread or Bot and sends only the
//! cropped PNG through the existing image attachment pipeline.

mod capture;
mod chooser;
mod geometry;

pub(crate) use capture::FrozenDesktop;
pub(crate) use chooser::{AskTarget, BotCandidate, Chooser, ThreadCandidate, build_chooser};

use crate::{
    input::{self, Input},
    theme::*,
};
pub(crate) use capture::cleanup_staging_dir;
use capture::{foreground_window, new_staging_dir, prune_stale_staging, write_crop_png};
use geometry::{
    HANDLE_TOLERANCE_PX, MonitorGeometry, PhysicalPoint, PhysicalRect, SelectionState,
    handle_points,
};
use gpui::{
    AnyElement, AnyWindowHandle, Bounds, Context, CursorStyle, DisplayId, Entity, EventEmitter,
    Focusable, ImageSource, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    Pixels, Point, Render, RenderImage, Role, SharedString, Subscription, Task, Window, canvas,
    div, img, prelude::*, px,
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Persisted default when `Preferences::keybindings` has no entry for
/// `App: Ask the Screen`.
pub(crate) const DEFAULT_SHORTCUT: &str = "alt-q";
pub(crate) const KEYBINDING: &str = "App: Ask the Screen";
const STAGING_MAX_AGE: Duration = Duration::from_secs(24 * 3600);

/// Resolves the shortcut from preferences (or the default / disabled state).
pub(crate) fn shortcut_from_prefs(prefs: &crate::settings::Preferences) -> Option<String> {
    match prefs.keybindings.get(KEYBINDING) {
        Some(Some(value)) => {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_owned())
        }
        Some(None) => None,
        None => Some(DEFAULT_SHORTCUT.into()),
    }
}

/// Shell-owned hotkey/overlay lifecycle state.
#[derive(Default)]
pub(crate) struct Controller {
    pub screen: Option<Entity<AskScreen>>,
    pub windows: Vec<AnyWindowHandle>,
    pub events: Option<Subscription>,
    pub task: Option<Task<()>>,
    pub capture: Option<Task<()>>,
    pub opening: bool,
    pub config: String,
    pub retry: u64,
    pub error: Option<String>,
    pub announced_error: Option<String>,
    pub previous_foreground: Option<isize>,
    pub staging_dir: Option<PathBuf>,
    /// The dock seat that asked, when the capture was started from one.
    pub seat: Option<crate::shell::SeatId>,
    #[cfg(any(windows, target_os = "linux"))]
    pub registration: Option<crate::global_hotkey::Registration>,
}

impl Controller {
    /// Re-registers only when the preference/shortcut/retry changed. Returns
    /// the receiver that drives the overlay when a new registration succeeded.
    pub(crate) fn configure(
        &mut self,
        prefs: &crate::settings::Preferences,
        allow_register: bool,
    ) -> Option<async_channel::Receiver<()>> {
        let shortcut = shortcut_from_prefs(prefs);
        let config = format!(
            "{}:{}:{}",
            prefs.ask_screen,
            shortcut.as_deref().unwrap_or(""),
            self.retry
        );
        if self.config == config {
            return None;
        }
        self.config = config;
        self.error = None;
        #[cfg(any(windows, target_os = "linux"))]
        {
            // Unregister the old chord before asking for the new one.
            self.registration = None;
            if crate::platform::ask_screen()
                && prefs.ask_screen
                && allow_register
                && let Some(shortcut) = shortcut
            {
                match crate::global_hotkey::Registration::new(&shortcut) {
                    Ok((registration, receiver)) => {
                        self.registration = Some(registration);
                        return Some(receiver);
                    }
                    Err(error) => self.error = Some(error.user_message()),
                }
            }
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = (prefs, allow_register, shortcut);
        None
    }

    pub(crate) fn retry(&mut self) {
        self.retry = self.retry.wrapping_add(1);
    }

    pub(crate) fn is_open(&self) -> bool {
        self.screen.is_some() || !self.windows.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Submission {
    pub target: AskTarget,
    pub note: String,
    pub image: PathBuf,
    pub staging_dir: PathBuf,
}

pub(crate) enum Event {
    Cancel,
    Confirm(Submission),
}

pub(crate) struct OverlayMonitor {
    pub display_id: DisplayId,
    pub bounds: Bounds<Pixels>,
    pub geometry: MonitorGeometry,
    pub image: Option<Arc<RenderImage>>,
}

/// Shared state and per-session capture for all monitor overlay windows.
pub(crate) struct AskScreen {
    desktop: Arc<FrozenDesktop>,
    monitors: Vec<OverlayMonitor>,
    control_monitor: usize,
    selection: SelectionState,
    chooser: Chooser,
    input: Entity<Input>,
    preview: Option<Arc<RenderImage>>,
    busy: bool,
    error: Option<String>,
    staging_dir: PathBuf,
    generation: u64,
    cancelled: Arc<AtomicBool>,
    closed: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Event> for AskScreen {}

impl AskScreen {
    pub(crate) fn new(
        desktop: Arc<FrozenDesktop>,
        monitors: Vec<OverlayMonitor>,
        control_monitor: usize,
        chooser: Chooser,
        staging_dir: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = Input::field(
                "Ask the screen note",
                "Add a note (optional)…",
                content(0.42),
                cx,
            );
            input.set_font_size(14.);
            input.set_line_height(20.);
            input.set_min_height(20.);
            input.set_max_height(20.);
            input.set_max_chars(500);
            input
        });
        let submitted = cx.subscribe(&input, |this, _, _: &input::Submitted, cx| {
            if !this.chooser.open {
                this.confirm(cx);
            }
        });
        let release = cx.on_release(|this, cx| {
            this.cancelled.store(true, Ordering::SeqCst);
            cleanup_staging_dir(&this.staging_dir);
            if let Some(preview) = this.preview.take() {
                cx.drop_image(preview, None);
            }
            for monitor in &mut this.monitors {
                if let Some(image) = monitor.image.take() {
                    cx.drop_image(image, None);
                }
            }
        });
        let selection = SelectionState::new(desktop.bounds);
        Self {
            desktop,
            monitors,
            control_monitor,
            selection,
            chooser,
            input,
            preview: None,
            busy: false,
            error: None,
            staging_dir,
            generation: 0,
            cancelled: Arc::new(AtomicBool::new(false)),
            closed: false,
            _subscriptions: vec![submitted, release],
        }
    }

    pub(crate) fn focus_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.input.focus_handle(cx), cx);
    }

    pub(crate) fn set_error(&mut self, error: String, cx: &mut Context<Self>) {
        self.error = Some(error);
        self.busy = false;
        cx.notify();
    }

    fn physical_point(&self, monitor: usize, position: Point<Pixels>) -> Option<PhysicalPoint> {
        let monitor = self.monitors.get(monitor)?;
        Some(
            monitor
                .geometry
                .to_physical(position.x.as_f32(), position.y.as_f32()),
        )
    }

    fn tolerance(&self, monitor: usize) -> i32 {
        let scale = self
            .monitors
            .get(monitor)
            .map_or(1., |monitor| monitor.geometry.scale);
        (HANDLE_TOLERANCE_PX as f32 * scale)
            .round()
            .max(HANDLE_TOLERANCE_PX as f32) as i32
    }

    pub(crate) fn pointer_down(
        &mut self,
        monitor: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.closed {
            return;
        }
        let Some(point) = self.physical_point(monitor, position) else {
            return;
        };
        self.chooser.close();
        self.selection.pointer_down(point, self.tolerance(monitor));
        if let Some(preview) = self.preview.take() {
            cx.drop_image(preview, None);
        }
        self.error = None;
        cx.notify();
    }

    pub(crate) fn pointer_move(
        &mut self,
        monitor: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !self.selection.dragging() || self.busy || self.closed {
            return;
        }
        let Some(point) = self.physical_point(monitor, position) else {
            return;
        };
        if self.selection.pointer_move(point) {
            cx.notify();
        }
    }

    pub(crate) fn pointer_up(
        &mut self,
        monitor: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if !self.selection.dragging() || self.closed {
            return;
        }
        if let Some(point) = self.physical_point(monitor, position) {
            self.selection.pointer_up(point);
        } else {
            self.selection.cancel_drag();
        }
        self.refresh_preview(cx);
        cx.notify();
    }

    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        let next = self.selection.selection.and_then(|selection| {
            let crop = self.desktop.crop(selection).ok()?;
            let thumb = image::imageops::thumbnail(&crop, 240, 150);
            Some(drawable(thumb))
        });
        if let Some(previous) = self.preview.take() {
            cx.drop_image(previous, None);
        }
        self.preview = next;
    }

    pub(crate) fn toggle_chooser(&mut self, cx: &mut Context<Self>) {
        self.chooser.toggle();
        cx.notify();
    }

    pub(crate) fn choose_target(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let chosen = self.chooser.select(index);
        if chosen {
            self.error = None;
            cx.notify();
        }
        chosen
    }

    pub(crate) fn step_chooser(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.chooser.open {
            self.chooser.step_highlight(delta);
            cx.notify();
        }
    }

    pub(crate) fn pick_highlighted(&mut self, cx: &mut Context<Self>) -> bool {
        let picked = self.chooser.pick_highlighted();
        if picked {
            self.error = None;
            cx.notify();
        }
        picked
    }

    pub(crate) fn cycle_target(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.chooser.cycle_selected(delta) {
            self.error = None;
            cx.notify();
        }
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.generation = self.generation.wrapping_add(1);
        self.cancelled.store(true, Ordering::SeqCst);
        cleanup_staging_dir(&self.staging_dir);
        cx.emit(Event::Cancel);
        cx.notify();
    }

    pub(crate) fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.closed {
            return;
        }
        if !self.selection.can_confirm() {
            self.error = Some("Drag to select an area first.".into());
            cx.notify();
            return;
        }
        let Some(target) = self.chooser.selected_target().cloned() else {
            self.error =
                Some("Closed. Open a thread or create a Bot before using Ask the screen.".into());
            cx.notify();
            return;
        };
        let selection = self.selection.selection.expect("can_confirm checks it");
        let note = self.input.read(cx).content.trim().to_owned();
        let desktop = self.desktop.clone();
        let staging = self.staging_dir.clone();
        let cancelled = self.cancelled.clone();
        let generation = self.generation;
        self.busy = true;
        self.error = None;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let result = write_crop_png(&desktop, selection, &staging);
            if cancelled.load(Ordering::SeqCst) {
                cleanup_staging_dir(&staging);
                return Err("Cancelled".to_owned());
            }
            result
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if this.closed
                    || this.cancelled.load(Ordering::SeqCst)
                    || this.generation != generation
                {
                    if this.closed {
                        cleanup_staging_dir(&this.staging_dir);
                    }
                    return;
                }
                this.busy = false;
                match result {
                    Ok(image) => cx.emit(Event::Confirm(Submission {
                        target,
                        note,
                        image,
                        staging_dir: this.staging_dir.clone(),
                    })),
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

struct PanelProps {
    geometry: MonitorGeometry,
    preview: Option<Arc<RenderImage>>,
    targets: Vec<AskTarget>,
    selected: usize,
    chooser_open: bool,
    highlight: usize,
    busy: bool,
    can_confirm: bool,
    size: Option<(i32, i32)>,
    error: Option<String>,
    input: Entity<Input>,
}

/// Root view of one monitor overlay window.
pub(crate) struct OverlayView {
    screen: Entity<AskScreen>,
    monitor: usize,
    control: bool,
    _observe: Subscription,
}

impl OverlayView {
    pub(crate) fn new(
        screen: Entity<AskScreen>,
        monitor: usize,
        control: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe(&screen, |_, _, cx| cx.notify());
        Self {
            screen,
            monitor,
            control,
            _observe: observe,
        }
    }

    pub(crate) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.control {
            crate::platform::focus_popup(window);
            self.screen
                .update(cx, |screen, cx| screen.focus_input(window, cx));
        }
    }

    fn pointer_down(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let monitor = self.monitor;
        self.screen
            .update(cx, |screen, cx| screen.pointer_down(monitor, position, cx));
    }

    fn pointer_move(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let monitor = self.monitor;
        self.screen
            .update(cx, |screen, cx| screen.pointer_move(monitor, position, cx));
    }

    fn pointer_up(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let monitor = self.monitor;
        self.screen
            .update(cx, |screen, cx| screen.pointer_up(monitor, position, cx));
        if self.control {
            self.screen
                .update(cx, |screen, cx| screen.focus_input(window, cx));
        }
    }

    fn key_down(&mut self, event: &gpui::KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "escape" {
            self.screen.update(cx, |screen, cx| screen.cancel(cx));
            cx.stop_propagation();
            return;
        }
        if !self.control {
            return;
        }
        let composing = self.screen.read(cx).input.read(cx).is_composing();
        if key == "enter" && !composing {
            self.screen.update(cx, |screen, cx| {
                if screen.chooser.open {
                    screen.pick_highlighted(cx);
                } else {
                    screen.confirm(cx);
                }
            });
            cx.stop_propagation();
        } else if key == "tab" {
            self.screen.update(cx, |screen, cx| {
                if screen.chooser.open {
                    screen.step_chooser(1, cx);
                } else {
                    screen.cycle_target(1, cx);
                }
            });
            cx.stop_propagation();
        } else if matches!(key, "up" | "down") && self.screen.read(cx).chooser.open {
            let delta = if key == "down" { 1 } else { -1 };
            self.screen
                .update(cx, |screen, cx| screen.step_chooser(delta, cx));
            cx.stop_propagation();
        }
    }

    /// GPUI only delivers element `on_mouse_move`/`on_mouse_up` while the
    /// pointer is over the window; while dragging, window-level listeners keep
    /// the selection following the pointer across monitors and outside bounds.
    fn drag_watch(&self, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let moves = view.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let _ = moves.update(cx, |this, cx| this.pointer_move(event.position, cx));
                    }
                });
                let releases = view.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = releases
                            .update(cx, |this, cx| this.pointer_up(event.position, window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }

    fn chooser_row(
        &self,
        index: usize,
        target: &AskTarget,
        highlighted: bool,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = target.key();
        let label = target.label().to_owned();
        let detail = target.detail();
        let kind = target.kind_label();
        div()
            .id(("ask-target", index))
            .debug_selector(move || format!("ask-target-{key}"))
            .role(Role::MenuItem)
            .aria_label(format!("Send to {label}"))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py(px(7.))
            .text_size(px(12.5))
            .text_color(content(1.))
            .when(highlighted, |d| d.bg(content(0.12)))
            .when(!highlighted && selected, |d| d.bg(content(0.06)))
            .hover(|s| s.bg(content(0.1)))
            .on_click(cx.listener(move |this, _, window, cx| {
                let chosen = this
                    .screen
                    .update(cx, |screen, cx| screen.choose_target(index, cx));
                if chosen {
                    let control = this.control;
                    this.screen.update(cx, |screen, cx| {
                        if control {
                            screen.focus_input(window, cx);
                        }
                    });
                }
            }))
            .child(
                icon(
                    match target {
                        AskTarget::Thread { .. } => "message-square",
                        AskTarget::Bot { .. } => "bot",
                    },
                    14.,
                )
                .text_color(content(0.55)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(SharedString::from(label)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.))
                    .text_color(content(0.45))
                    .child(format!("{kind} · {detail}")),
            )
            .into_any_element()
    }

    fn control_panel(&self, props: PanelProps, cx: &mut Context<Self>) -> AnyElement {
        let PanelProps {
            geometry,
            preview,
            targets,
            selected,
            chooser_open,
            highlight,
            busy,
            can_confirm,
            size,
            error,
            input,
        } = props;
        let selected_target = targets.get(selected);
        let preview_box = match preview {
            Some(image) => div()
                .w(px(132.))
                .h(px(82.))
                .flex_shrink_0()
                .rounded(px(10.))
                .overflow_hidden()
                .border_1()
                .border_color(content(0.15))
                .child(
                    img(ImageSource::Render(image))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                )
                .into_any_element(),
            None => div()
                .w(px(132.))
                .h(px(82.))
                .flex_shrink_0()
                .rounded(px(10.))
                .border_1()
                .border_dashed()
                .border_color(content(0.22))
                .bg(content(0.04))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .text_size(px(11.))
                .text_color(content(0.5))
                .child(icon("maximize-2", 18.).text_color(content(0.5)))
                .child("Drag to select")
                .into_any_element(),
        };

        let size_label = match size {
            Some((width, height)) if can_confirm => format!("{width} × {height} px"),
            _ => "No selection".into(),
        };

        let chip = div()
            .id("ask-target-chip")
            .debug_selector(|| "ask-target-chip".into())
            .role(Role::Button)
            .aria_label("Choose target thread or Bot")
            .cursor_pointer()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(9.))
            .border_1()
            .border_color(content(0.16))
            .bg(content(0.05))
            .px_2()
            .py(px(6.))
            .text_size(px(12.))
            .hover(|s| s.bg(content(0.1)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.screen
                    .update(cx, |screen, cx| screen.toggle_chooser(cx));
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.))
                    .text_color(content(0.42))
                    .child("TO"),
            )
            .when_some(selected_target, |d, target| {
                d.child(
                    icon(
                        match target {
                            AskTarget::Thread { .. } => "message-square",
                            AskTarget::Bot { .. } => "bot",
                        },
                        14.,
                    )
                    .text_color(content(0.65)),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w(px(280.))
                        .truncate()
                        .text_color(content(0.95))
                        .child(SharedString::from(target.label().to_owned())),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(10.5))
                        .text_color(content(0.42))
                        .child(target.kind_label()),
                )
            })
            .when(selected_target.is_none(), |d| {
                d.child(
                    div()
                        .text_color(gpui::rgb(0xf87171))
                        .child("No thread or Bot available"),
                )
            })
            .when(targets.len() > 1, |d| {
                d.child(icon("chevron-down", 12.).text_color(content(0.45)))
            });

        let note_box = div()
            .rounded(px(9.))
            .border_1()
            .border_color(content(0.14))
            .bg(content(0.04))
            .px_3()
            .py(px(7.))
            .child(input);

        let hints = div()
            .min_w_0()
            .flex_1()
            .truncate()
            .text_size(px(10.5))
            .text_color(content(0.42))
            .child("Drag to select · Resize from edges/corners · Tab switches target");

        let cancel = div()
            .id("ask-screen-cancel")
            .debug_selector(|| "ask-screen-cancel".into())
            .role(Role::Button)
            .aria_label("Cancel Ask the screen")
            .cursor_pointer()
            .rounded(px(9.))
            .border_1()
            .border_color(content(0.14))
            .px_3()
            .py(px(7.))
            .text_size(px(12.))
            .text_color(content(0.75))
            .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.screen.update(cx, |screen, cx| screen.cancel(cx));
            }))
            .child("Cancel");

        let send_enabled = can_confirm && !busy && selected_target.is_some();
        let send = div()
            .id("ask-screen-send")
            .debug_selector(|| "ask-screen-send".into())
            .role(Role::Button)
            .aria_label("Send capture")
            .when(send_enabled, |d| d.cursor_pointer())
            .flex()
            .items_center()
            .gap_1p5()
            .rounded(px(9.))
            .px_3()
            .py(px(7.))
            .text_size(px(12.))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(if send_enabled {
                gpui::rgb(0x0b1220).into()
            } else {
                content(0.38)
            })
            .bg(if send_enabled {
                gpui::rgb(0x60a5fa).into()
            } else {
                content(0.08)
            })
            .child(icon("send", 13.).text_color(if send_enabled {
                gpui::rgb(0x0b1220).into()
            } else {
                content(0.38)
            }))
            .child(if busy { "Sending…" } else { "Send" })
            .when(send_enabled, |d| {
                d.hover(|s| s.bg(gpui::rgb(0x93c5fd)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.screen.update(cx, |screen, cx| screen.confirm(cx));
                    }))
            });

        let list = chooser_open.then(|| {
            div()
                .id("ask-screen-targets")
                .debug_selector(|| "ask-screen-targets".into())
                .flex()
                .flex_col()
                .rounded(px(10.))
                .border_1()
                .border_color(content(0.12))
                .bg(content(0.03))
                .overflow_hidden()
                .children(targets.iter().enumerate().map(|(index, target)| {
                    self.chooser_row(index, target, index == highlight, index == selected, cx)
                }))
                .into_any_element()
        });

        let panel_width = (geometry.logical_width() - 32.).clamp(300., 660.);
        div()
            .id("ask-screen-panel")
            .debug_selector(|| "ask-screen-panel".into())
            .occlude()
            .w(px(panel_width))
            .rounded(px(16.))
            .border_1()
            .border_color(content(0.16))
            .bg(floating_fill().opacity(0.97))
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_3()
            .text_color(content(1.))
            .font_family(crate::fonts::UI)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(preview_box)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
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
                                            .text_size(px(13.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .child("Ask the screen"),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(crate::fonts::mono())
                                            .text_size(px(10.5))
                                            .text_color(content(0.55))
                                            .child(size_label),
                                    ),
                            )
                            .child(chip)
                            .child(note_box),
                    ),
            )
            .children(list)
            .when_some(error, |d, error| {
                d.child(
                    div()
                        .id("ask-screen-error")
                        .role(Role::Alert)
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(gpui::rgb(0xf87171))
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(hints)
                    .child(cancel)
                    .child(send),
            )
            .into_any_element()
    }
}

impl Render for OverlayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (
            image,
            geometry,
            selection,
            preview,
            targets,
            selected,
            chooser_open,
            highlight,
            busy,
            can_confirm,
            error,
            input,
            monitor,
            screen,
        ) = {
            let screen = self.screen.read(cx);
            let monitor = &screen.monitors[self.monitor];
            (
                monitor.image.clone(),
                monitor.geometry,
                screen.selection.selection,
                screen.preview.clone(),
                screen.chooser.targets.clone(),
                screen.chooser.selected,
                screen.chooser.open,
                screen.chooser.highlight,
                screen.busy,
                screen.selection.can_confirm() && !screen.chooser.targets.is_empty(),
                screen.error.clone(),
                screen.input.clone(),
                monitor.geometry,
                self.screen.clone(),
            )
        };
        let physical = geometry.physical();
        let logical_size = (
            geometry.logical_width().max(1.),
            geometry.logical_height().max(1.),
        );
        let selection_on_monitor = selection.and_then(|rect| rect.intersect(&physical));
        let selection_logical = selection_on_monitor.map(|rect| rect.to_logical(&geometry));
        let selection_full = selection.map(|rect| (rect.width, rect.height));
        let control = self.control && self.monitor == screen.read(cx).control_monitor;

        let mut root = div()
            .id(("ask-screen", self.monitor))
            .debug_selector(|| format!("ask-screen-{}", self.monitor))
            .key_context("AskScreen")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(gpui::rgb(0x050505))
            .cursor(CursorStyle::Crosshair)
            .capture_key_down(
                cx.listener(|this, event: &gpui::KeyDownEvent, _window, cx| {
                    this.key_down(event, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _window, cx| {
                    this.pointer_down(event.position, cx);
                }),
            )
            .child(self.drag_watch(cx));

        if let Some(image) = image {
            root = root.child(
                img(ImageSource::Render(image))
                    .absolute()
                    .left(px(0.))
                    .top(px(0.))
                    .w(px(logical_size.0))
                    .h(px(logical_size.1)),
            );
        }
        root = root.child(div().absolute().inset_0().bg(gpui::rgba(0x0000008c)));

        if let (Some(_), Some(logical)) = (selection_on_monitor, selection_logical) {
            // Show the frozen crop un-dimmed inside the selection, clipped so
            // nothing outside the selected rectangle is ever repainted bright.
            root = root.child(
                div()
                    .absolute()
                    .left(px(logical.x))
                    .top(px(logical.y))
                    .w(px(logical.width))
                    .h(px(logical.height))
                    .overflow_hidden()
                    .when_some(
                        self.screen.read(cx).monitors[self.monitor].image.clone(),
                        |d, image| {
                            d.child(
                                img(ImageSource::Render(image))
                                    .absolute()
                                    .left(px(-logical.x))
                                    .top(px(-logical.y))
                                    .w(px(logical_size.0))
                                    .h(px(logical_size.1)),
                            )
                        },
                    ),
            );
            root = root.child(
                div()
                    .absolute()
                    .left(px(logical.x))
                    .top(px(logical.y))
                    .w(px(logical.width))
                    .h(px(logical.height))
                    .border_2()
                    .border_color(gpui::rgb(0x60a5fa)),
            );
            // Resize handles live on whichever monitor owns each handle point.
            if let Some(global_selection) = selection {
                for (_, point) in handle_points(global_selection) {
                    if !physical_contains_or_touches(&physical, point) {
                        continue;
                    }
                    let (x, y) = geometry.to_logical(point);
                    root = root.child(
                        div()
                            .absolute()
                            .left(px(x - 4.))
                            .top(px(y - 4.))
                            .size(px(8.))
                            .rounded(px(2.))
                            .border_1()
                            .border_color(gpui::rgb(0x60a5fa))
                            .bg(gpui::white()),
                    );
                }
            }
        }

        if control {
            if selection.is_none() {
                root = root.child(
                    div()
                        .absolute()
                        .top(px(22.))
                        .left(px(0.))
                        .right(px(0.))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .rounded_full()
                                .border_1()
                                .border_color(content(0.14))
                                .bg(floating_fill().opacity(0.94))
                                .px_4()
                                .py_2()
                                .text_size(px(12.5))
                                .text_color(content(0.9))
                                .child("Drag to select a region · Enter sends · Esc cancels"),
                        ),
                );
            }
            root = root.child(
                div()
                    .absolute()
                    .left(px(0.))
                    .right(px(0.))
                    .bottom(px(22.))
                    .flex()
                    .justify_center()
                    .child(self.control_panel(
                        PanelProps {
                            geometry: monitor,
                            preview,
                            targets,
                            selected,
                            chooser_open,
                            highlight,
                            busy,
                            can_confirm,
                            size: selection_full,
                            error,
                            input,
                        },
                        cx,
                    )),
            );
        }
        let _ = window;
        root
    }
}

fn physical_contains_or_touches(bounds: &PhysicalRect, point: PhysicalPoint) -> bool {
    point.x >= bounds.x
        && point.x <= bounds.right()
        && point.y >= bounds.y
        && point.y <= bounds.bottom()
}

/// GPUI draws BGRA, and captures are RGBA.
fn drawable(mut image: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(image)]))
}

/// Prepares overlay monitor windows for the GPUI displays that match the
/// captured monitors. Returns them with the control monitor index.
/// The capture's scale, or the display's own when the capture cannot tell it.
fn overlay_scale(monitor: &capture::MonitorCapture, display: Bounds<Pixels>) -> f32 {
    let width = display.size.width.as_f32();
    if cfg!(target_os = "linux") && width > 0. {
        monitor.physical.width as f32 / width
    } else {
        monitor.scale
    }
}

pub(crate) fn overlay_monitors(
    desktop: &FrozenDesktop,
    displays: &[std::rc::Rc<dyn gpui::PlatformDisplay>],
) -> (Vec<OverlayMonitor>, usize) {
    let mut overlays = Vec::new();
    let control_source = desktop.focus_monitor();
    let mut control_overlay = None;
    for (source_index, monitor) in desktop.monitors.iter().enumerate() {
        let Some(display) = monitor.display_id.and_then(|id| {
            displays
                .iter()
                .find(|display| u64::from(display.id()) == id)
        }) else {
            continue;
        };
        let Some(image) = desktop.monitor_image(monitor) else {
            continue;
        };
        let overlay_index = overlays.len();
        if source_index == control_source {
            control_overlay = Some(overlay_index);
        }
        overlays.push(OverlayMonitor {
            display_id: display.id(),
            bounds: display.bounds(),
            geometry: MonitorGeometry::new(
                monitor.physical,
                overlay_scale(monitor, display.bounds()),
            ),
            image: Some(drawable(image)),
        });
    }
    let control = control_overlay.unwrap_or_else(|| {
        desktop
            .cursor
            .and_then(|cursor| {
                overlays
                    .iter()
                    .position(|overlay| overlay.geometry.contains(cursor))
            })
            .unwrap_or(0)
    });
    (overlays, control)
}

/// Opens all monitor overlay windows. Called by the Shell once the frozen
/// capture is ready. Returns the control window handle to focus.
pub(crate) fn open_overlay_windows(
    screen: Entity<AskScreen>,
    control: usize,
    cx: &mut Context<crate::shell::Shell>,
) -> Result<Vec<AnyWindowHandle>, String> {
    let layout = {
        let screen = screen.read(cx);
        screen
            .monitors
            .iter()
            .enumerate()
            .map(|(index, monitor)| (index, monitor.bounds, monitor.display_id))
            .collect::<Vec<_>>()
    };
    let mut handles: Vec<AnyWindowHandle> = Vec::new();
    for (index, bounds, display_id) in layout {
        let is_control = index == control;
        let options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            display_id: Some(display_id),
            kind: gpui::WindowKind::PopUp,
            titlebar: None,
            focus: false,
            show: true,
            is_resizable: false,
            is_minimizable: false,
            is_movable: false,
            app_id: Some("ai.esagra.nativecode.ask-screen".into()),
            ..Default::default()
        };
        let screen_for_window = screen.clone();
        let handle = cx.open_window(options, move |window, cx| {
            if is_control {
                crate::window_style::borderless_popup(window);
            } else {
                crate::window_style::non_activating_popup(window);
            }
            cx.new(|cx| OverlayView::new(screen_for_window, index, is_control, cx))
        });
        match handle {
            Ok(handle) => handles.push(handle.into()),
            Err(error) => {
                for handle in handles {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                }
                return Err(format!("Could not open the capture overlay: {error}"));
            }
        }
    }
    if let Some(handle) = handles
        .get(control)
        .copied()
        .and_then(|handle| handle.downcast::<OverlayView>())
    {
        let _ = handle.update(cx, |view, window, cx| view.focus(window, cx));
    }
    Ok(handles)
}

/// Creates a session staging directory handle and prunes abandoned ones.
pub(crate) fn prepare_staging() -> PathBuf {
    prune_stale_staging(STAGING_MAX_AGE);
    new_staging_dir()
}

pub(crate) fn previous_foreground() -> Option<isize> {
    foreground_window()
}

pub(crate) fn restore_previous_foreground(raw: isize) {
    crate::ask_screen::capture::restore_foreground(raw);
}

pub(crate) fn capture_desktop() -> Result<FrozenDesktop, String> {
    crate::ask_screen::capture::capture_desktop()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Preferences;

    #[test]
    fn shortcut_defaults_to_alt_q_and_honors_disable_and_rebind() {
        let prefs = Preferences::default();
        assert_eq!(shortcut_from_prefs(&prefs).as_deref(), Some("alt-q"));
        let mut disabled = prefs.clone();
        disabled.keybindings.insert(KEYBINDING.into(), None);
        assert_eq!(shortcut_from_prefs(&disabled), None);
        let mut rebound = prefs;
        rebound
            .keybindings
            .insert(KEYBINDING.into(), Some("ctrl-alt-q".into()));
        assert_eq!(shortcut_from_prefs(&rebound).as_deref(), Some("ctrl-alt-q"));
    }

    #[test]
    fn controller_only_reconfigures_on_change_and_clears_errors_on_retry() {
        let mut controller = Controller::default();
        let mut prefs = Preferences::default();
        assert!(controller.configure(&prefs, false).is_none());
        // A registration error survives unrelated preference applies...
        controller.error = Some("already in use".into());
        assert!(controller.configure(&prefs, false).is_none());
        assert_eq!(controller.error.as_deref(), Some("already in use"));
        // ...and a changed preference or explicit retry re-evaluates it.
        prefs.ask_screen = false;
        controller.configure(&prefs, false);
        assert!(controller.error.is_none());
        controller.retry();
        assert_ne!(controller.retry, 0);
    }

    #[test]
    fn the_overlay_keeps_the_screen_colors() {
        let red = image::RgbaImage::from_pixel(1, 1, image::Rgba([200, 20, 3, 255]));
        assert_eq!(drawable(red).as_bytes(0), Some(&[3, 20, 200, 255][..]));
    }

    #[gpui::test]
    fn cancel_emits_only_cancel_and_never_sends(cx: &mut gpui::TestAppContext) {
        use std::sync::Mutex;
        let temp = std::env::temp_dir().join(format!(
            "native-code-ask-screen-cancel-{}-{}",
            std::process::id(),
            native_code_core::bot::new_id()
        ));
        let staging = temp.join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join("selection.png"), b"partial").unwrap();
        let image = image::RgbaImage::from_pixel(40, 30, image::Rgba([9, 8, 7, 255]));
        let desktop = Arc::new(FrozenDesktop {
            bounds: PhysicalRect::new(0, 0, 40, 30),
            image,
            monitors: Vec::new(),
            cursor: None,
        });
        let chooser = Chooser::new(
            vec![AskTarget::Bot {
                id: "ghost".into(),
                name: "Ghost".into(),
            }],
            0,
        );
        let staging_for_screen = staging.clone();
        let screen = cx.update(|cx| {
            cx.new(|cx| AskScreen::new(desktop, Vec::new(), 0, chooser, staging_for_screen, cx))
        });
        let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&screen, move |_, event: &Event, _| {
                sink.lock().unwrap().push(match event {
                    Event::Cancel => "cancel",
                    Event::Confirm(_) => "confirm",
                });
            })
        });
        screen.update(cx, |screen, cx| {
            // Confirming without a selection must not send either.
            screen.confirm(cx);
            assert!(screen.error.as_deref().unwrap().contains("Drag to select"));
            screen.cancel(cx);
            // Cancel is final: a later confirm cannot emit a submission.
            screen.confirm(cx);
        });
        cx.run_until_parked();
        assert_eq!(*events.lock().unwrap(), vec!["cancel"]);
        assert!(!staging.exists(), "cancel removes the staging directory");
        let _ = std::fs::remove_dir_all(&temp);
    }

    #[test]
    fn overlay_monitor_mapping_matches_display_ids_and_keeps_cursor_control() {
        use super::capture::MonitorCapture;
        // Synthetic desktop with two monitors; GPUI's platform displays are
        // replaced by the matching geometry check.
        let bounds = PhysicalRect::new(-1920, 0, 4480, 1440);
        let image = image::RgbaImage::from_pixel(4480, 1440, image::Rgba([1, 2, 3, 255]));
        let desktop = FrozenDesktop {
            bounds,
            image,
            monitors: vec![
                MonitorCapture {
                    display_id: Some(10),
                    physical: PhysicalRect::new(-1920, 0, 1920, 1080),
                    scale: 1.0,
                },
                MonitorCapture {
                    display_id: Some(11),
                    physical: PhysicalRect::new(0, 0, 2560, 1440),
                    scale: 1.5,
                },
            ],
            cursor: Some(PhysicalPoint { x: -100, y: 100 }),
        };
        assert_eq!(desktop.focus_monitor(), 0);
        assert_eq!(
            desktop.monitor_at(PhysicalPoint { x: 1000, y: 100 }),
            Some(1)
        );
        assert!(overlay_monitors(&desktop, &[]).0.is_empty());
    }
}
