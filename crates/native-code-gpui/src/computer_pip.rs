//! Floating live Computer Use preview (picture-in-picture).
//!
//! Mirrors the browser PiP: a draggable, resizable card over the chat fed by
//! the core [`ComputerService`] preview stream. Capture runs only while the
//! card is visible and a Computer Use turn is active; frames are bounded,
//! latest-only and dropped as soon as the card closes.
use crate::{
    floating_pip::{
        PipHeaderSpec, pip_footer, pip_header, pip_icon_button, pip_placeholder, pip_resize_grip,
        pip_shell, tint, truncate_pip,
    },
    theme::*,
};
use gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, ImageSource, MouseButton,
    ObjectFit, Render, RenderImage, Role, Task, Window, div, img, prelude::*, px,
};
use native_code_core::computer::{ComputerService, PreviewFrame, PreviewSnapshot};
use std::{sync::Arc, time::Duration};

pub(crate) enum ComputerPipEvent {
    StartMove { x: f32, y: f32 },
    StartResize { x: f32, y: f32 },
    OpenSettings,
    Close,
}

pub(crate) struct ComputerPip {
    service: Arc<ComputerService>,
    active: bool,
    snapshot: PreviewSnapshot,
    frame: Option<Arc<RenderImage>>,
    last_frame_seq: u64,
    focus: FocusHandle,
    _poll: Task<()>,
}

impl EventEmitter<ComputerPipEvent> for ComputerPip {}

impl Focusable for ComputerPip {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ComputerPip {
    pub(crate) fn new(service: Arc<ComputerService>, cx: &mut Context<Self>) -> Self {
        let mut pip = Self {
            snapshot: service.preview_snapshot(),
            service,
            active: false,
            frame: None,
            last_frame_seq: 0,
            focus: cx.focus_handle(),
            _poll: cx.spawn(async move |_this, _cx| {}),
        };
        pip._poll = cx.spawn(async move |this, cx| {
            loop {
                let delay = this
                    .update(cx, |this, _| {
                        if this.active && this.snapshot.active {
                            90
                        } else if this.active {
                            280
                        } else {
                            500
                        }
                    })
                    .unwrap_or(500);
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
        self.service.set_preview_visible(active);
        if !active {
            self.last_frame_seq = 0;
            if let Some(previous) = self.frame.take() {
                cx.drop_image(previous, None);
            }
        } else {
            self.tick(cx);
        }
        cx.notify();
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let snapshot = self.service.preview_snapshot();
        if snapshot != self.snapshot {
            if snapshot.error.is_some() && snapshot.error != self.snapshot.error {
                log::error!(
                    target: "native_code_gpui::computer",
                    "Computer Use failed: {}",
                    snapshot.error.as_deref().unwrap_or("unknown error"),
                );
            }
            self.snapshot = snapshot;
            changed = true;
        }
        if self.active {
            match self.service.latest_preview_frame() {
                Some(frame) if frame.sequence != self.last_frame_seq => {
                    self.install_frame(frame, cx);
                    changed = true;
                }
                Some(_) => {}
                None => {
                    if let Some(previous) = self.frame.take() {
                        cx.drop_image(previous, None);
                        self.last_frame_seq = 0;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn install_frame(&mut self, frame: Arc<PreviewFrame>, cx: &mut Context<Self>) {
        self.last_frame_seq = frame.sequence;
        let (width, height) = (frame.width, frame.height);
        let rgba = match Arc::try_unwrap(frame) {
            Ok(frame) => frame.rgba,
            Err(frame) => frame.rgba.clone(),
        };
        let Some(buffer) = image::RgbaImage::from_raw(width, height, rgba) else {
            return;
        };
        let next = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(previous) = self.frame.replace(next) {
            cx.drop_image(previous, None);
        }
    }

    fn status(&self) -> (&'static str, gpui::Hsla) {
        if self.snapshot.active {
            ("Working", picked_accent())
        } else {
            match self.snapshot.state.as_str() {
                "error" => ("Error", tint(0xf87171, 0.95)),
                "waiting" => ("Ready", content(0.45)),
                "idle" | "paused" | "live" => ("Paused", tint(0xfbbf24, 0.95)),
                _ => ("Idle", content(0.4)),
            }
        }
    }

    fn accent(&self) -> gpui::Hsla {
        if self.snapshot.active {
            picked_accent()
        } else {
            tint(0xfbbf24, 0.45)
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let (status_label, status_tint) = self.status();
        let app = self.snapshot.app.trim();
        let title = self.snapshot.title.trim();
        let heading = match (app.is_empty(), title.is_empty()) {
            (false, false) => format!("Computer Use · {app} — {title}"),
            (true, false) => format!("Computer Use · {title}"),
            _ => "Computer Use".to_owned(),
        };
        let mut bg = status_tint;
        bg.a = 0.12;
        let actions = vec![
            div()
                .flex_shrink_0()
                .rounded_full()
                .bg(bg)
                .px(px(6.))
                .py(px(1.))
                .text_size(px(9.5))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(status_tint)
                .child(status_label)
                .into_any_element(),
            pip_icon_button(
                "computer-pip-settings",
                "Open Computer Use settings",
                "settings",
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(ComputerPipEvent::OpenSettings);
            }))
            .into_any_element(),
            pip_icon_button("computer-pip-close", "Close live preview", "close")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(ComputerPipEvent::Close);
                }))
                .into_any_element(),
        ];
        pip_header(
            PipHeaderSpec {
                id: "computer-pip-header",
                debug: "computer-pip-header",
                aria_label: "Floating Computer Use live preview",
                icon_path: "cursor-magic",
                dot_color: if self.snapshot.active {
                    picked_accent()
                } else {
                    status_tint
                },
                accent: picked_accent(),
            },
            heading,
            self.snapshot.active && self.frame.is_none(),
            actions,
            |x, y, cx| cx.emit(ComputerPipEvent::StartMove { x, y }),
            cx,
        )
    }

    fn body(&self, cx: &mut Context<Self>) -> AnyElement {
        let content: AnyElement = if let Some(frame) = &self.frame {
            div()
                .size_full()
                .bg(background_base())
                .flex()
                .items_center()
                .justify_center()
                .child(
                    img(ImageSource::Render(frame.clone()))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element()
        } else if let Some(error) = self.snapshot.error.clone() {
            pip_placeholder(
                gpui::svg()
                    .path("alert-circle")
                    .size(px(20.))
                    .text_color(tint(0xf87171, 0.95)),
                &truncate_pip(&error, 140),
            )
        } else if self.snapshot.active || self.snapshot.state == "waiting" {
            pip_placeholder(
                crate::right_panel::spinner("computer-pip-waiting", "loader-03", 18.),
                "Waiting for the next live capture…",
            )
        } else {
            pip_placeholder(
                gpui::svg()
                    .path("cursor-magic")
                    .size(px(22.))
                    .text_color(picked_accent()),
                "The agent's desktop activity appears here live, without taking focus.",
            )
        };
        let footer = if let Some(error) = &self.snapshot.error {
            truncate_pip(error, 90)
        } else if !self.snapshot.action.is_empty() {
            format!(
                "{} · {} · {}",
                self.snapshot.action,
                if self.snapshot.runtime_running {
                    "engine running"
                } else {
                    "engine idle"
                },
                if self.snapshot.state == "waiting" {
                    "waiting for a window action"
                } else if self.snapshot.active {
                    "background delivery"
                } else {
                    "stream paused"
                }
            )
        } else if self.snapshot.state == "idle" {
            "Stream paused · waiting for the next turn".into()
        } else {
            "Non-intrusive background mode · no focus steal".into()
        };
        div()
            .id("computer-pip-body")
            .debug_selector(|| "computer-pip-body".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(background_base())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(content)
            .child(pip_footer(
                "computer-pip-footer",
                if self.snapshot.active {
                    "LIVE"
                } else {
                    "PAUSED"
                },
                self.accent(),
                footer,
            ))
            .child(pip_resize_grip(
                "computer-pip-resize",
                "computer-pip-resize",
                |x, y, cx| cx.emit(ComputerPipEvent::StartResize { x, y }),
                cx,
            ))
            .into_any_element()
    }
}

impl Render for ComputerPip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        pip_shell(self.accent(), self.header(cx), self.body(cx))
            .id("computer-pip")
            .debug_selector(|| "computer-pip".into())
            .role(Role::Region)
            .aria_label("Floating live Computer Use preview")
            .key_context("ComputerPip")
            .track_focus(&self.focus)
    }
}
