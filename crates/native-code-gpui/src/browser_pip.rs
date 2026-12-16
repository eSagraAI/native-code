//! Floating live browser preview (picture-in-picture) over the chat.
//!
//! It consumes the same [`BrowserService`] as the sidebar browser: frames come
//! from the shared screencast slot and viewer visibility is reference-counted by
//! the core (`BrowserViewer::Pip`), so closing one surface keeps the other live.
use crate::{browser::tab_title, theme::*};
use gpui::{
    AnyElement, App, Context, CursorStyle, Div, EventEmitter, FocusHandle, Focusable, FontWeight,
    ImageSource, MouseButton, MouseDownEvent, ObjectFit, Render, RenderImage, Role, Stateful, Task,
    Window, div, img, prelude::*, px,
};
use native_code_core::browser::{BrowserService, BrowserViewer, FramePixels, TabInfo, UiSnapshot};
use std::{sync::Arc, time::Duration};

pub(crate) enum BrowserPipEvent {
    /// The header started a drag at this window-space pointer position.
    StartMove { x: f32, y: f32 },
    /// The corner grip started a resize at this window-space pointer position.
    StartResize { x: f32, y: f32 },
    /// Open (and focus) the same browser in the right sidebar.
    OpenInSidebar,
    /// Hide the floating preview; the browser keeps running.
    Close,
}

pub(crate) struct BrowserPip {
    service: BrowserService,
    active: bool,
    service_started: bool,
    ui: UiSnapshot,
    frame: Option<Arc<RenderImage>>,
    last_frame_seq: u64,
    focus: FocusHandle,
    _poll: Task<()>,
}

impl EventEmitter<BrowserPipEvent> for BrowserPip {}

impl Focusable for BrowserPip {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BrowserPip {
    pub(crate) fn new(service: BrowserService, cx: &mut Context<Self>) -> Self {
        let mut pip = Self {
            service,
            active: false,
            service_started: false,
            ui: UiSnapshot::default(),
            frame: None,
            last_frame_seq: 0,
            focus: cx.focus_handle(),
            _poll: cx.spawn(async move |_this, _cx| {}),
        };
        pip.ui = pip.service.ui_snapshot();
        pip._poll = cx.spawn(async move |this, cx| {
            loop {
                let active = this.update(cx, |this, _| this.active).unwrap_or(false);
                let delay = if active { 16 } else { 220 };
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
            }
        });
        pip
    }

    pub(crate) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.service.set_viewer_visible(BrowserViewer::Pip, active);
        if active {
            if !self.service_started || !self.ui.running {
                self.start_service(cx);
            } else {
                self.tick(cx);
            }
        }
        cx.notify();
    }

    fn start_service(&mut self, cx: &mut Context<Self>) {
        if self.service_started {
            return;
        }
        self.service_started = true;
        let service = self.service.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.open() });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.service.record_error(Some(error));
                    this.service_started = false;
                }
                this.tick(cx);
            });
        })
        .detach();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let snapshot = self.service.ui_snapshot();
        let state_changed = self.ui.running != snapshot.running
            || self.ui.launching != snapshot.launching
            || self.ui.error != snapshot.error
            || self.ui.tabs != snapshot.tabs
            || self.ui.active != snapshot.active
            || self.ui.dialog != snapshot.dialog;
        if state_changed {
            changed = true;
            if !snapshot.running && !snapshot.launching {
                // A failed start must be retryable the next time the preview opens.
                self.service_started = false;
            } else if snapshot.running {
                self.service_started = true;
            }
        }
        self.ui = snapshot;
        if self.active
            && self.ui.running
            && let Some(frame) = self.service.latest_frame()
            && frame.sequence != self.last_frame_seq
        {
            self.install_frame(frame, cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn install_frame(&mut self, frame: Arc<FramePixels>, cx: &mut Context<Self>) {
        self.last_frame_seq = frame.sequence;
        let (width, height) = (frame.width, frame.height);
        let pixels = match Arc::try_unwrap(frame) {
            Ok(frame) => frame.pixels,
            Err(frame) => frame.pixels.clone(),
        };
        let Some(buffer) = image::RgbaImage::from_raw(width, height, pixels) else {
            return;
        };
        let next = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(previous) = self.frame.replace(next) {
            cx.drop_image(previous, None);
        }
    }

    fn active_tab(&self) -> Option<&TabInfo> {
        self.ui
            .tabs
            .iter()
            .find(|tab| tab.active)
            .or_else(|| self.ui.tabs.first())
    }

    fn header(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let tab = self.active_tab().cloned();
        let title = match &tab {
            Some(tab) => tab_title(tab),
            None => "Live browser preview".into(),
        };
        let loading = tab.as_ref().is_some_and(|tab| tab.loading) || self.ui.launching;
        div()
            .id("browser-pip-header")
            .debug_selector(|| "browser-pip-header".into())
            .role(Role::Toolbar)
            .aria_label("Floating browser preview")
            .h(px(30.))
            .flex_shrink_0()
            .w_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .bg(content(0.055))
            .border_b_1()
            .border_color(content(0.06))
            .cursor(CursorStyle::OpenHand)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    cx.emit(BrowserPipEvent::StartMove {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    });
                }),
            )
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(if self.ui.running {
                        picked_accent()
                    } else {
                        content(0.3)
                    }),
            )
            .child(
                gpui::svg()
                    .path("globe")
                    .size(px(13.))
                    .text_color(picked_accent())
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.92))
                    .child(title),
            )
            .when(loading, |d| {
                d.child(crate::right_panel::spinner(
                    "browser-pip-loading",
                    "loader-03",
                    12.,
                ))
            })
            .child(
                pip_icon_button(
                    "browser-pip-open-sidebar",
                    "Open browser in sidebar",
                    "sidebar-right",
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(BrowserPipEvent::OpenInSidebar);
                })),
            )
            .child(
                pip_icon_button("browser-pip-close", "Close floating preview", "close")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(BrowserPipEvent::Close);
                    })),
            )
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.active_tab().cloned();
        let error = self.ui.error.clone().or_else(|| {
            (!self.ui.running && self.service_started).then(|| "Starting browser…".into())
        });
        let content: AnyElement = if let Some(frame) = &self.frame {
            img(ImageSource::Render(frame.clone()))
                .size_full()
                .object_fit(ObjectFit::Fill)
                .into_any_element()
        } else if self.ui.launching || (self.service_started && !self.ui.running && error.is_none())
        {
            pip_placeholder(
                crate::right_panel::spinner("browser-pip-launching", "loader-03", 18.),
                "Starting the integrated browser…",
            )
        } else if let Some(error) = error.filter(|_| self.ui.error.is_some()) {
            pip_placeholder(
                gpui::svg()
                    .path("alert-circle")
                    .size(px(20.))
                    .text_color(tint(0xff6467, 0.95)),
                &truncate(&error, 120),
            )
        } else if self.ui.running {
            pip_placeholder(
                crate::right_panel::spinner("browser-pip-connecting", "loader-03", 18.),
                "Connecting to the page…",
            )
        } else {
            pip_placeholder(
                gpui::svg()
                    .path("globe")
                    .size(px(22.))
                    .text_color(picked_accent()),
                "Open a page in the browser and it appears here live.",
            )
        };
        let footer_text = if let Some(dialog) = &self.ui.dialog {
            format!("{} dialog waiting…", dialog.kind)
        } else if let Some(tab) = &tab {
            if tab.url.is_empty() || tab.url == "about:blank" {
                "about:blank".into()
            } else {
                tab.url.clone()
            }
        } else if self.ui.launching {
            "Launching isolated engine…".into()
        } else {
            "Isolated profile".into()
        };
        div()
            .id("browser-pip-body")
            .debug_selector(|| "browser-pip-body".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(background_base())
            .cursor(CursorStyle::PointingHand)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(BrowserPipEvent::OpenInSidebar);
            }))
            .child(content)
            .child(
                div()
                    .id("browser-pip-footer")
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(22.))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .bg(black(0.58))
                    .text_size(px(10.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(picked_accent())
                            .child("LIVE"),
                    )
                    .child(div().text_color(white(0.45)).flex_shrink_0().child("·"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(white(0.92))
                            .child(footer_text),
                    ),
            )
            .child(
                div()
                    .id("browser-pip-resize")
                    .debug_selector(|| "browser-pip-resize".into())
                    .role(Role::Button)
                    .aria_label("Resize floating preview")
                    .absolute()
                    .bottom(px(0.))
                    .right(px(0.))
                    .size(px(22.))
                    .cursor(CursorStyle::ResizeUpRightDownLeft)
                    .flex()
                    .items_end()
                    .justify_end()
                    .p(px(3.))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            cx.emit(BrowserPipEvent::StartResize {
                                x: event.position.x.as_f32(),
                                y: event.position.y.as_f32(),
                            });
                        }),
                    )
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .w(px(9.))
                            .h(px(9.))
                            .border_r_2()
                            .border_b_2()
                            .border_color(white(0.78))
                            .rounded_br(px(2.)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for BrowserPip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("browser-pip")
            .debug_selector(|| "browser-pip".into())
            .role(Role::Region)
            .aria_label("Floating live browser preview")
            .key_context("BrowserPip")
            .track_focus(&self.focus)
            .size_full()
            .rounded(px(13.))
            .overflow_hidden()
            .border_1()
            .border_color(picked_accent().opacity(0.38))
            .bg(pane_fill())
            .text_color(content(0.96))
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(14.), black(0.32)).blur_radius(px(36.)),
                gpui::BoxShadow::new(px(0.), px(1.), black(0.25)).blur_radius(px(4.)),
            ])
            .flex()
            .flex_col()
            .child(self.header(cx))
            .child(self.body(cx))
    }
}

/// Fits the saved preview geometry inside the current window while preserving
/// the user's size as far as possible. Runs every frame, so shrinking the
/// window keeps the card reachable without overwriting the saved spot.
pub(crate) fn clamp_rect(
    state: crate::workspace::FloatingBrowserState,
    vw: f32,
    vh: f32,
) -> (f32, f32, f32, f32) {
    let vw = vw.max(1.);
    let vh = vh.max(1.);
    let max_w = (vw - 16.).max(220.);
    let min_w = 260f32.min(max_w);
    let upper_w = 900f32.min(max_w).max(min_w);
    let w = state.width.clamp(min_w, upper_w);
    let max_h = (vh - 56.).max(140.);
    let min_h = 170f32.min(max_h);
    let upper_h = 700f32.min(max_h).max(min_h);
    let h = state.height.clamp(min_h, upper_h);
    let max_x = (vw - w - 8.).max(8.);
    let x = state.x.clamp(8., max_x);
    let max_y = (vh - h - 8.).max(8.);
    let min_y = 44f32.min(max_y);
    let y = state.y.clamp(min_y, max_y);
    (x, y, w, h)
}

fn pip_placeholder(icon: impl IntoElement, message: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(24.))
        .pb(px(18.))
        .text_align(gpui::TextAlign::Center)
        .child(icon)
        .child(
            div()
                .text_size(px(11.))
                .text_color(content(0.62))
                .child(message.to_owned()),
        )
        .into_any_element()
}

fn pip_icon_button(id: &'static str, label: &'static str, path: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .size(px(22.))
        .flex_shrink_0()
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .hover(|s| s.bg(content(0.12)))
        .child(
            gpui::svg()
                .path(path)
                .size(px(13.))
                .text_color(content(0.68)),
        )
}

fn truncate(text: &str, max: usize) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= max {
        return single;
    }
    let mut out: String = single.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn tint(color: u32, alpha: f32) -> gpui::Hsla {
    let mut value: gpui::Hsla = gpui::rgb(color).into();
    value.a = alpha;
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::FloatingBrowserState;

    #[test]
    fn floating_preview_clamps_to_window_and_keeps_useful_size() {
        let saved = FloatingBrowserState {
            x: 198.,
            y: 300.,
            width: 360.,
            height: 232.,
            placed: true,
        };
        assert_eq!(clamp_rect(saved, 1175., 801.), (198., 300., 360., 232.));
        // Off-screen saved positions come back inside the current window.
        let lost = FloatingBrowserState {
            x: 5000.,
            y: 2000.,
            placed: true,
            ..saved
        };
        assert_eq!(clamp_rect(lost, 1175., 801.), (807., 561., 360., 232.));
        // A smaller window shrinks the card and keeps it on screen.
        let (x, y, w, h) = clamp_rect(saved, 400., 300.);
        assert!(x >= 8. && x + w <= 392.);
        assert!(y >= 44. && y + h <= 292.);
        assert!(w >= 220. && h >= 140.);
        let (x, y, w, h) = clamp_rect(saved, 240., 200.);
        assert_eq!((x, y, w, h), (8., 48., 224., 144.));
        // Absurd sizes collapse to the minimum useful card inside the window.
        let huge = FloatingBrowserState {
            x: -50.,
            y: -50.,
            width: 4000.,
            height: 4000.,
            placed: true,
        };
        let (x, y, w, h) = clamp_rect(huge, 1000., 700.);
        assert_eq!((x, y, w, h), (8., 44., 900., 644.));
    }

    #[test]
    fn saved_geometry_round_trips_through_workspace_serialization() {
        let state = FloatingBrowserState {
            x: 123.5,
            y: 250.,
            width: 410.,
            height: 268.,
            placed: true,
        };
        let workspace = crate::workspace::Workspace {
            pip_browser_open: true,
            pip_browser: state,
            ..Default::default()
        };
        let json = serde_json::to_string(&workspace).unwrap();
        let restored: crate::workspace::Workspace = serde_json::from_str(&json).unwrap();
        assert!(restored.pip_browser_open);
        assert_eq!(restored.pip_browser, state);
        // Older workspaces without the fields load with sensible defaults.
        let legacy: crate::workspace::Workspace = serde_json::from_str("{}").unwrap();
        assert!(!legacy.pip_browser_open);
        assert_eq!(legacy.pip_browser, FloatingBrowserState::default());
    }
}
