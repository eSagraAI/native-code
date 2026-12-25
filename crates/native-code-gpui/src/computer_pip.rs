//! Floating live Computer Use preview (picture-in-picture).
//!
//! Mirrors the browser PiP: a draggable, resizable glass card over the chat fed
//! by the core [`ComputerService`] preview stream. Capture runs only while the
//! card is visible and a Computer Use turn is active; frames are bounded,
//! latest-only and dropped as soon as the card closes.
use crate::{
    floating_pip::{
        PipFooterSpec, PipGesture, PipGlyph, PipHeaderModel, PipHeaderSpec, pip_footer,
        pip_frame_reveal, pip_gesture_end, pip_header, pip_icon_button, pip_placeholder,
        pip_placeholder_action, pip_resize_grip, pip_screen, pip_shell, pip_status_chip,
        truncate_pip,
    },
    status::State,
    theme::*,
};
use gpui::{
    AnyElement, App, Context, CursorStyle, EventEmitter, FocusHandle, Focusable, ImageSource,
    MouseButton, MouseDownEvent, ObjectFit, Render, RenderImage, Role, Task, Window, div, img,
    prelude::*,
};
use native_code_core::computer::{ComputerService, PreviewFrame, PreviewSnapshot};
use std::{sync::Arc, time::Duration};

pub(crate) enum ComputerPipEvent {
    StartMove {
        x: f32,
        y: f32,
    },
    StartResize {
        x: f32,
        y: f32,
    },
    OpenSettings,
    /// Show a Bot's desktop full size, to look at it or take over.
    OpenDesktop,
    Close,
}

pub(crate) struct ComputerPip {
    service: Arc<ComputerService>,
    active: bool,
    snapshot: PreviewSnapshot,
    frame: Option<Arc<RenderImage>>,
    last_frame_seq: u64,
    focus: FocusHandle,
    gesture: Option<PipGesture>,
    _poll: Task<()>,
}

impl EventEmitter<ComputerPipEvent> for ComputerPip {}

impl Focusable for ComputerPip {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Semantic pill for the Computer Use card: `WORKING` while captures flow,
/// `LOADING` while the turn is active without a frame yet, `PAUSED` when the
/// stream rests, `READY` while waiting for a window target, `ERROR` on failure
/// and `IDLE` otherwise. The bool marks a live/working accent surface.
pub(crate) fn computer_pip_phase(
    snapshot: &PreviewSnapshot,
    has_frame: bool,
) -> (State, &'static str, bool) {
    if snapshot.error.is_some() || snapshot.state == "error" {
        (State::Failed, "ERROR", false)
    } else if snapshot.active && !has_frame {
        (State::Running, "LOADING", true)
    } else if snapshot.active {
        (State::Running, "WORKING", true)
    } else {
        match snapshot.state.as_str() {
            "waiting" => (State::Idle, "READY", false),
            "idle" | "paused" | "live" => (State::Waiting, "PAUSED", false),
            _ => (State::Idle, "IDLE", false),
        }
    }
}

/// Header identity: the target app as the title with the window title below,
/// falling back to "Computer Use" plus what the stream is doing.
pub(crate) fn computer_pip_heading(
    snapshot: &PreviewSnapshot,
    phase_label: &'static str,
) -> (String, String) {
    let app = snapshot.app.trim();
    let window = snapshot.title.trim();
    let fallback = match phase_label {
        "LOADING" => "Starting live capture…",
        "READY" => "Waiting for a target window",
        "PAUSED" => "Stream paused",
        "IDLE" => "Waiting for the next turn",
        "ERROR" => "Capture unavailable",
        _ => "Live desktop preview",
    };
    match (app.is_empty(), window.is_empty()) {
        (false, false) => (app.to_owned(), window.to_owned()),
        (false, true) => (app.to_owned(), fallback.to_owned()),
        (true, false) => ("Computer Use".to_owned(), window.to_owned()),
        (true, true) => ("Computer Use".to_owned(), fallback.to_owned()),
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
            gesture: None,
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

    pub(crate) fn service(&self) -> &Arc<ComputerService> {
        &self.service
    }

    /// Points the card at another desktop: this PC's or one of the Bots'.
    pub(crate) fn show(&mut self, service: Arc<ComputerService>, cx: &mut Context<Self>) {
        if Arc::ptr_eq(&self.service, &service) {
            return;
        }
        let active = self.active;
        self.set_active(false, cx);
        self.snapshot = service.preview_snapshot();
        self.service = service;
        self.set_active(active, cx);
    }

    pub(crate) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.service.set_preview_visible(active);
        if !active {
            self.gesture = None;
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
        let Some(next) = crate::desktop_view::picture(width, height, rgba) else {
            return;
        };
        if let Some(previous) = self.frame.replace(next) {
            cx.drop_image(previous, None);
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let phase = computer_pip_phase(&self.snapshot, self.frame.is_some());
        let (mut title, mut subtitle) = computer_pip_heading(&self.snapshot, phase.1);
        let remote = self.service.is_remote();
        let desktop = self.snapshot.title.trim();
        if remote && !desktop.is_empty() {
            title = desktop.to_owned();
            subtitle = "Bot desktop".to_owned();
        }
        let mut actions = vec![
            pip_icon_button(
                "computer-pip-settings",
                if remote {
                    "Open Bot desktop settings"
                } else {
                    "Open Computer Use settings"
                },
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
        if remote {
            actions.insert(
                0,
                pip_icon_button("computer-pip-open", "Open this desktop", "desktop")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(ComputerPipEvent::OpenDesktop);
                    }))
                    .into_any_element(),
            );
        }
        let on_move = cx.listener(|this: &mut Self, event: &MouseDownEvent, _, cx| {
            this.gesture = Some(PipGesture::Move);
            cx.emit(ComputerPipEvent::StartMove {
                x: event.position.x.as_f32(),
                y: event.position.y.as_f32(),
            });
            cx.notify();
        });
        pip_header(
            PipHeaderSpec {
                id: "computer-pip-header",
                debug: "computer-pip-header",
                aria_label: "Floating Computer Use live preview",
                icon_path: "app-window",
                accent: picked_accent(),
                live: phase.2,
            },
            PipHeaderModel {
                title,
                subtitle,
                loading: phase.1 == "LOADING",
                dragging: self.gesture == Some(PipGesture::Move),
            },
            pip_status_chip(
                "computer-pip-status-dot",
                "computer-pip-status",
                phase.0,
                phase.1,
                cx.reduce_motion(),
            ),
            actions,
            on_move,
        )
    }

    fn body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let phase = computer_pip_phase(&self.snapshot, self.frame.is_some());
        let content: AnyElement = if let Some(frame) = &self.frame {
            pip_frame_reveal(
                "computer-pip-frame-reveal",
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
                    ),
            )
        } else if phase.0 == State::Failed {
            let hint = self
                .snapshot
                .error
                .as_deref()
                .map(|error| truncate_pip(error, 140))
                .unwrap_or_else(|| "The capture engine reported an error.".into());
            let open = pip_placeholder_action(
                "computer-pip-error-settings",
                "Open settings",
                Some("settings"),
                true,
                cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(ComputerPipEvent::OpenSettings);
                }),
            )
            .into_any_element();
            pip_placeholder(
                PipGlyph::Icon {
                    path: "alert-circle",
                    tone: State::Failed.tone(),
                },
                "Computer Use error",
                &hint,
                vec![open],
            )
        } else if self.snapshot.active || self.snapshot.state == "waiting" {
            let title = if self.snapshot.state == "waiting" {
                "Waiting for a window action"
            } else {
                "Waiting for live capture"
            };
            pip_placeholder(
                PipGlyph::Spinner {
                    id: "computer-pip-waiting",
                    tone: accent_text(),
                },
                title,
                "The next live frame appears as soon as the agent acts.",
                vec![],
            )
        } else {
            pip_placeholder(
                PipGlyph::Icon {
                    path: "cursor-magic",
                    tone: accent_text(),
                },
                "Live desktop preview",
                "The agent's desktop activity appears here live, without taking focus.",
                vec![],
            )
        };
        let footer = if phase.0 == State::Failed {
            self.snapshot
                .error
                .as_deref()
                .map(|error| truncate_pip(error, 90))
                .unwrap_or_else(|| "Capture error · check Computer Use settings".into())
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
        } else if self.service.is_remote() {
            "The Bot's own desktop, apart from your screen".into()
        } else {
            "Non-intrusive background mode · no focus steal".into()
        };
        let dragging = self.gesture == Some(PipGesture::Move);
        div()
            .id("computer-pip-body")
            .debug_selector(|| "computer-pip-body".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .when(dragging, |d| d.cursor(CursorStyle::ClosedHand))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(pip_screen(content))
            .child(pip_footer(
                PipFooterSpec {
                    id: "computer-pip-footer",
                    dot_id: "computer-pip-footer-dot",
                    state: phase.0,
                    label: phase.1,
                    pulse: phase.2,
                    reduced: cx.reduce_motion(),
                    text: footer,
                    mono: false,
                },
                vec![],
            ))
            .child(pip_resize_grip(
                "computer-pip-resize",
                "computer-pip-resize",
                cx.listener(|this: &mut Self, event: &MouseDownEvent, _, cx| {
                    this.gesture = Some(PipGesture::Resize);
                    cx.emit(ComputerPipEvent::StartResize {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    });
                    cx.notify();
                }),
            ))
            .into_any_element()
    }
}

impl Render for ComputerPip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = computer_pip_phase(&self.snapshot, self.frame.is_some());
        let gesture = self.gesture;
        let header = self.header(cx);
        let body = self.body(cx);
        pip_shell(
            picked_accent(),
            phase.2,
            gesture == Some(PipGesture::Resize),
            header,
            body,
        )
        .id("computer-pip")
        .debug_selector(|| "computer-pip".into())
        .role(Role::Region)
        .aria_label("Floating live Computer Use preview")
        .key_context("ComputerPip")
        .track_focus(&self.focus)
        .when(gesture.is_some(), |d| {
            d.child(pip_gesture_end(cx, |this: &mut Self, cx| {
                if this.gesture.take().is_some() {
                    cx.notify();
                }
            }))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(state: &str) -> PreviewSnapshot {
        PreviewSnapshot {
            state: state.into(),
            ..Default::default()
        }
    }

    #[test]
    fn computer_phase_maps_stream_states_to_pills() {
        assert_eq!(
            computer_pip_phase(&snapshot(""), false),
            (State::Idle, "IDLE", false)
        );
        assert_eq!(
            computer_pip_phase(&snapshot("waiting"), false),
            (State::Idle, "READY", false)
        );
        assert_eq!(
            computer_pip_phase(&snapshot("paused"), false),
            (State::Waiting, "PAUSED", false)
        );
        assert_eq!(
            computer_pip_phase(&snapshot("live"), false),
            (State::Waiting, "PAUSED", false)
        );
        let live = PreviewSnapshot {
            active: true,
            ..snapshot("live")
        };
        assert_eq!(
            computer_pip_phase(&live, true),
            (State::Running, "WORKING", true)
        );
        assert_eq!(
            computer_pip_phase(&live, false),
            (State::Running, "LOADING", true)
        );
        let failed = PreviewSnapshot {
            state: "live".into(),
            error: Some("driver crashed".into()),
            ..Default::default()
        };
        assert_eq!(
            computer_pip_phase(&failed, true),
            (State::Failed, "ERROR", false)
        );
        assert_eq!(
            computer_pip_phase(&snapshot("error"), false),
            (State::Failed, "ERROR", false)
        );
    }

    #[test]
    fn computer_heading_prefers_the_target_app_and_window() {
        let target = PreviewSnapshot {
            app: "Notepad".into(),
            title: "Untitled — Notepad".into(),
            state: "live".into(),
            ..Default::default()
        };
        assert_eq!(
            computer_pip_heading(&target, "WORKING"),
            ("Notepad".to_owned(), "Untitled — Notepad".to_owned())
        );
        let app_only = PreviewSnapshot {
            app: "Notepad".into(),
            state: "paused".into(),
            ..Default::default()
        };
        assert_eq!(
            computer_pip_heading(&app_only, "PAUSED"),
            ("Notepad".to_owned(), "Stream paused".to_owned())
        );
        let window_only = PreviewSnapshot {
            title: "Inbox (3)".into(),
            state: "live".into(),
            ..Default::default()
        };
        assert_eq!(
            computer_pip_heading(&window_only, "WORKING"),
            ("Computer Use".to_owned(), "Inbox (3)".to_owned())
        );
        assert_eq!(
            computer_pip_heading(&snapshot(""), "IDLE"),
            (
                "Computer Use".to_owned(),
                "Waiting for the next turn".to_owned()
            )
        );
    }
}
