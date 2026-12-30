//! Floating live browser preview (picture-in-picture) over the chat.
//!
//! It consumes the same [`BrowserService`] as the sidebar browser: frames come
//! from the shared screencast slot and viewer visibility is reference-counted by
//! the core (`BrowserViewer::Pip`), so closing one surface keeps the other live.
use crate::{
    browser::tab_title,
    floating_pip::{
        PipFooterSpec, PipGesture, PipGlyph, PipHeaderModel, PipHeaderSpec, pip_footer,
        pip_footer_button, pip_frame_reveal, pip_gesture_end, pip_header, pip_icon_button,
        pip_placeholder, pip_placeholder_action, pip_resize_grip, pip_screen, pip_shell,
        pip_status_chip, truncate_pip,
    },
    status::State,
    theme::*,
};
use gpui::{
    AnyElement, App, Context, CursorStyle, EventEmitter, FocusHandle, Focusable, ImageSource,
    MouseButton, MouseDownEvent, ObjectFit, Render, RenderImage, Role, Task, Window, div, img,
    prelude::*,
};
use native_code_core::browser::{BrowserService, BrowserViewer, FramePixels, TabInfo, UiSnapshot};
use std::sync::Arc;
use std::time::Duration;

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
    gesture: Option<PipGesture>,
    _poll: Task<()>,
    poll_wake: async_channel::Sender<()>,
}

impl EventEmitter<BrowserPipEvent> for BrowserPip {}

impl Focusable for BrowserPip {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Semantic pill for the browser card: `LOADING` while starting or waiting
/// for the first frame, `LIVE` once frames flow, `ERROR` on failure and `IDLE`
/// when the engine is not running. The bool marks a live accent surface.
pub(crate) fn browser_pip_phase(
    ui: &UiSnapshot,
    starting: bool,
    has_frame: bool,
) -> (State, &'static str, bool) {
    if ui.launching {
        (State::Running, "LOADING", true)
    } else if ui.error.is_some() {
        (State::Failed, "ERROR", false)
    } else if starting || (ui.running && !has_frame) {
        (State::Running, "LOADING", true)
    } else if ui.running {
        (State::Running, "LIVE", true)
    } else {
        (State::Idle, "IDLE", false)
    }
}

/// Subtitle for the header: the page's host, `about:blank`, or a readable
/// shortened URL when the scheme has no host (local files, data URLs...).
pub(crate) fn browser_subtitle(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() || url == "about:blank" {
        return "about:blank".into();
    }
    let without_scheme = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let host = without_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() {
        truncate_pip(url, 60)
    } else {
        host.to_owned()
    }
}

impl BrowserPip {
    pub(crate) fn new(service: BrowserService, cx: &mut Context<Self>) -> Self {
        let (wake_tx, wake_rx) = async_channel::bounded(1);
        let mut pip = Self {
            service,
            active: false,
            service_started: false,
            ui: UiSnapshot::default(),
            frame: None,
            last_frame_seq: 0,
            focus: cx.focus_handle(),
            gesture: None,
            _poll: cx.spawn(async move |_this, _cx| {}),
            poll_wake: wake_tx,
        };
        pip.ui = pip.service.ui_snapshot();
        pip._poll = cx.spawn(async move |this, cx| {
            loop {
                let active = this.update(cx, |this, _| this.active).unwrap_or(false);
                if !active {
                    // Hidden PiP stops polling; set_active wakes this task.
                    if wake_rx.recv().await.is_err() {
                        break;
                    }
                    continue;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if active && this.update(cx, |this, cx| this.tick(cx)).is_err() {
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
        if !active {
            self.gesture = None;
        }
        self.service.set_viewer_visible(BrowserViewer::Pip, active);
        if active {
            let _ = self.poll_wake.try_send(());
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

    /// Retry action for the error placeholder: clears the failure, reloads a
    /// running browser or launches the engine again when it never started.
    fn retry(&mut self, cx: &mut Context<Self>) {
        self.service.dismiss_error();
        self.tick(cx);
        if self.ui.running {
            let _ = self.service.reload();
        } else {
            self.service_started = false;
            self.start_service(cx);
        }
        cx.notify();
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

    fn starting(&self) -> bool {
        self.service_started && !self.ui.running && self.ui.error.is_none()
    }

    fn header(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.active_tab();
        let title = match tab {
            Some(tab) => tab_title(tab),
            None => "Live browser preview".into(),
        };
        let starting = self.starting();
        let phase = browser_pip_phase(&self.ui, starting, self.frame.is_some());
        let subtitle = match tab {
            Some(tab) => browser_subtitle(&tab.url),
            None if self.ui.launching || starting => "Launching isolated engine…".into(),
            None => "Isolated browser profile".into(),
        };
        let loading = self.ui.launching
            || (self.ui.error.is_none()
                && (tab.is_some_and(|tab| tab.loading) || phase.1 == "LOADING"));
        let actions = vec![
            pip_icon_button(
                "browser-pip-open-sidebar",
                "Open browser in sidebar",
                "sidebar-right",
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(BrowserPipEvent::OpenInSidebar);
            }))
            .into_any_element(),
            pip_icon_button("browser-pip-close", "Close floating preview", "close")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(BrowserPipEvent::Close);
                }))
                .into_any_element(),
        ];
        let on_move = cx.listener(|this: &mut Self, event: &MouseDownEvent, _, cx| {
            this.gesture = Some(PipGesture::Move);
            cx.emit(BrowserPipEvent::StartMove {
                x: event.position.x.as_f32(),
                y: event.position.y.as_f32(),
            });
            cx.notify();
        });
        pip_header(
            PipHeaderSpec {
                id: "browser-pip-header",
                debug: "browser-pip-header",
                aria_label: "Floating browser preview",
                icon_path: "globe",
                accent: picked_accent(),
                live: phase.2,
            },
            PipHeaderModel {
                title,
                subtitle,
                loading,
                dragging: self.gesture == Some(PipGesture::Move),
            },
            pip_status_chip(
                "browser-pip-status-dot",
                "browser-pip-status",
                phase.0,
                phase.1,
                cx.reduce_motion(),
            ),
            actions,
            on_move,
        )
    }

    fn body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let starting = self.starting();
        let phase = browser_pip_phase(&self.ui, starting, self.frame.is_some());
        let error = self.ui.error.clone();
        let content: AnyElement = if let Some(frame) = &self.frame {
            pip_frame_reveal(
                "browser-pip-frame-reveal",
                img(ImageSource::Render(frame.clone()))
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
        } else if self.ui.launching || starting {
            pip_placeholder(
                PipGlyph::Spinner {
                    id: "browser-pip-launching",
                    tone: accent_text(),
                },
                "Starting browser",
                "Launching the isolated engine…",
                vec![],
            )
        } else if let Some(error) = error.as_deref() {
            let retry = pip_placeholder_action(
                "browser-pip-retry",
                "Retry",
                Some("refresh"),
                true,
                cx.listener(|this: &mut Self, _, _, cx| {
                    cx.stop_propagation();
                    this.retry(cx);
                }),
            )
            .into_any_element();
            let open = pip_placeholder_action(
                "browser-pip-error-sidebar",
                "Open in sidebar",
                Some("sidebar-right"),
                false,
                cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(BrowserPipEvent::OpenInSidebar);
                }),
            )
            .into_any_element();
            pip_placeholder(
                PipGlyph::Icon {
                    path: "alert-circle",
                    tone: State::Failed.tone(),
                },
                "Browser error",
                &truncate_pip(error, 120),
                vec![retry, open],
            )
        } else if self.ui.running {
            pip_placeholder(
                PipGlyph::Spinner {
                    id: "browser-pip-connecting",
                    tone: accent_text(),
                },
                "Connecting to the page",
                "Waiting for the first live frame…",
                vec![],
            )
        } else {
            let open = pip_placeholder_action(
                "browser-pip-empty-sidebar",
                "Open in sidebar",
                Some("sidebar-right"),
                false,
                cx.listener(|_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(BrowserPipEvent::OpenInSidebar);
                }),
            )
            .into_any_element();
            pip_placeholder(
                PipGlyph::Icon {
                    path: "globe",
                    tone: accent_text(),
                },
                "No page open",
                "Open a page in the browser and it appears here live.",
                vec![open],
            )
        };
        let tab = self.active_tab();
        let footer_text = if let Some(error) = error.as_deref() {
            truncate_pip(error, 96)
        } else if let Some(dialog) = &self.ui.dialog {
            format!("{} dialog waiting…", dialog.kind)
        } else if let Some(tab) = tab {
            if tab.url.is_empty() || tab.url == "about:blank" {
                "about:blank".into()
            } else {
                tab.url.clone()
            }
        } else if self.ui.launching || starting {
            "Launching isolated engine…".into()
        } else {
            "Isolated profile".into()
        };
        let footer_bot = error.is_none() && self.ui.dialog.is_none() && tab.is_some();
        let quick = pip_footer_button(
            "browser-pip-footer-sidebar",
            "Open browser in sidebar",
            "sidebar-right",
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(|_, _, _, cx| {
            cx.stop_propagation();
            cx.emit(BrowserPipEvent::OpenInSidebar);
        }))
        .into_any_element();
        let mut footer_actions = Vec::with_capacity(2);
        if phase.0 == State::Failed {
            footer_actions.push(
                pip_footer_button("browser-pip-footer-retry", "Retry browser", "refresh")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this: &mut Self, _, _, cx| {
                        cx.stop_propagation();
                        this.retry(cx);
                    }))
                    .into_any_element(),
            );
        }
        footer_actions.push(quick);
        let dragging = self.gesture == Some(PipGesture::Move);
        div()
            .id("browser-pip-body")
            .debug_selector(|| "browser-pip-body".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .cursor(if dragging {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::PointingHand
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|_, _, _, cx| {
                cx.emit(BrowserPipEvent::OpenInSidebar);
            }))
            .child(pip_screen(content))
            .child(pip_footer(
                PipFooterSpec {
                    id: "browser-pip-footer",
                    dot_id: "browser-pip-footer-dot",
                    state: phase.0,
                    label: phase.1,
                    pulse: phase.2,
                    reduced: cx.reduce_motion(),
                    text: footer_text,
                    bot: footer_bot,
                },
                footer_actions,
            ))
            .child(pip_resize_grip(
                "browser-pip-resize",
                "browser-pip-resize",
                cx.listener(|this: &mut Self, event: &MouseDownEvent, _, cx| {
                    this.gesture = Some(PipGesture::Resize);
                    cx.emit(BrowserPipEvent::StartResize {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    });
                    cx.notify();
                }),
            ))
            .into_any_element()
    }
}

impl Render for BrowserPip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = browser_pip_phase(&self.ui, self.starting(), self.frame.is_some());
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
        .id("browser-pip")
        .debug_selector(|| "browser-pip".into())
        .role(Role::Region)
        .aria_label("Floating live browser preview")
        .key_context("BrowserPip")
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
    use crate::floating_pip::clamp_rect;
    use crate::workspace::{FloatingPipState, Workspace};

    #[test]
    fn browser_phase_maps_service_states_to_pills() {
        assert_eq!(
            browser_pip_phase(&UiSnapshot::default(), false, false),
            (State::Idle, "IDLE", false)
        );
        assert_eq!(
            browser_pip_phase(&UiSnapshot::default(), true, false),
            (State::Running, "LOADING", true)
        );
        let launching = UiSnapshot {
            launching: true,
            ..Default::default()
        };
        assert_eq!(
            browser_pip_phase(&launching, false, false),
            (State::Running, "LOADING", true)
        );
        let running = UiSnapshot {
            running: true,
            ..Default::default()
        };
        assert_eq!(
            browser_pip_phase(&running, false, false),
            (State::Running, "LOADING", true)
        );
        assert_eq!(
            browser_pip_phase(&running, false, true),
            (State::Running, "LIVE", true)
        );
        let failed = UiSnapshot {
            running: true,
            error: Some("launch failed".into()),
            ..Default::default()
        };
        assert_eq!(
            browser_pip_phase(&failed, false, true),
            (State::Failed, "ERROR", false)
        );
        // A new launch clears the old failure and reads as loading again.
        let relaunch = UiSnapshot {
            launching: true,
            error: Some("stale".into()),
            ..Default::default()
        };
        assert_eq!(
            browser_pip_phase(&relaunch, false, false),
            (State::Running, "LOADING", true)
        );
    }

    #[test]
    fn browser_subtitle_prefers_the_host_and_keeps_a_readable_fallback() {
        assert_eq!(
            browser_subtitle("https://example.com/docs/start"),
            "example.com"
        );
        assert_eq!(
            browser_subtitle("http://127.0.0.1:8765/index.html"),
            "127.0.0.1:8765"
        );
        assert_eq!(browser_subtitle("about:blank"), "about:blank");
        assert_eq!(browser_subtitle("  "), "about:blank");
        assert_eq!(
            browser_subtitle("file:///C:/tmp/page.html"),
            "file:///C:/tmp/page.html"
        );
    }

    #[test]
    fn floating_preview_clamps_to_window_and_keeps_useful_size() {
        let saved = FloatingPipState {
            x: 198.,
            y: 300.,
            width: 360.,
            height: 232.,
            placed: true,
        };
        assert_eq!(clamp_rect(saved, 1175., 801.), (198., 300., 360., 232.));
        // Off-screen saved positions come back inside the current window.
        let lost = FloatingPipState {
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
        let huge = FloatingPipState {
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
        let state = FloatingPipState {
            x: 123.5,
            y: 250.,
            width: 410.,
            height: 268.,
            placed: true,
        };
        let computer = FloatingPipState {
            x: 64.,
            y: 120.,
            width: 380.,
            height: 240.,
            placed: true,
        };
        let workspace = Workspace {
            pip_browser_open: true,
            pip_browser: state,
            pip_computer: computer,
            ..Default::default()
        };
        let json = serde_json::to_string(&workspace).unwrap();
        let restored: Workspace = serde_json::from_str(&json).unwrap();
        assert!(restored.pip_browser_open);
        assert_eq!(restored.pip_browser, state);
        assert_eq!(restored.pip_computer, computer);
        // Older workspaces without the fields load with sensible defaults.
        let legacy: Workspace = serde_json::from_str("{}").unwrap();
        assert!(!legacy.pip_browser_open);
        assert_eq!(legacy.pip_browser, FloatingPipState::default());
        assert_eq!(legacy.pip_computer, FloatingPipState::default());
    }
}
