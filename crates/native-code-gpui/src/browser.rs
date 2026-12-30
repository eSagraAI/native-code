//! Integrated browser surface for the right panel.
//!
//! The page pixels come from the core browser engine's CDP screencast; this
//! view owns chrome (tabs, address bar, find, zoom, history/bookmarks/downloads
//! overlays) and the annotation flow that hands a cropped capture plus context
//! to the active conversation composer.
use crate::{
    input::{self, Input},
    theme::*,
};
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, Div, ElementInputHandler, Entity,
    EntityInputHandler, EventEmitter, FocusHandle, Focusable, FontWeight, ImageSource, KeyBinding,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    PathPromptOptions, Render, RenderImage, Role, ScrollHandle, ScrollWheelEvent, SharedString,
    Stateful, Subscription, Task, UTF16Selection, Window, actions, canvas, div, img, prelude::*,
    px,
};
use native_code_core::browser::{
    AnnotationResult, Bookmark, BrowserService, BrowserViewer, FramePixels, HistoryEntry, TabInfo,
    UiSnapshot,
};
use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

actions!(
    browser,
    [
        FocusAddress,
        NewTab,
        CloseTab,
        ReopenTab,
        ReloadPage,
        BackPage,
        ForwardPage,
        ZoomInPage,
        ZoomOutPage,
        ResetZoomPage,
        ToggleBookmarkPage,
        OpenFind,
        AnnotatePage,
        ToggleInspectPage,
        ToggleDownloadsPage,
        ToggleHistoryPage,
        ToggleBookmarksPage,
        NextTabPage,
        PrevTabPage,
        BrowserTab,
        BrowserBackTab,
        BrowserEscape,
    ]
);

/// Registers browser shortcuts for the focused page surface. Contexts are
/// scoped so they never steal keys from the composer, terminal or editor.
pub(crate) fn bind(cx: &mut App) {
    let m = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let mut keys = vec![
        KeyBinding::new(&format!("{m}-l"), FocusAddress, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-t"), NewTab, Some("Browser")),
        KeyBinding::new(&format!("{m}-t"), NewTab, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-w"), CloseTab, Some("Browser")),
        KeyBinding::new(&format!("{m}-w"), CloseTab, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-shift-t"), ReopenTab, Some("Browser")),
        KeyBinding::new(&format!("{m}-shift-t"), ReopenTab, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-r"), ReloadPage, Some("BrowserPage")),
        KeyBinding::new("f5", ReloadPage, Some("BrowserPage")),
        KeyBinding::new("alt-left", BackPage, Some("BrowserPage")),
        KeyBinding::new("alt-right", ForwardPage, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-d"), ToggleBookmarkPage, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-f"), OpenFind, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-="), ZoomInPage, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-+"), ZoomInPage, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}--"), ZoomOutPage, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-0"), ResetZoomPage, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-shift-a"), AnnotatePage, Some("BrowserPage")),
        KeyBinding::new(
            &format!("{m}-shift-i"),
            ToggleInspectPage,
            Some("BrowserPage"),
        ),
        KeyBinding::new("f12", ToggleInspectPage, Some("BrowserPage")),
        KeyBinding::new(&format!("{m}-j"), ToggleDownloadsPage, Some("BrowserPage")),
        KeyBinding::new(
            &format!("{m}-shift-h"),
            ToggleHistoryPage,
            Some("BrowserPage"),
        ),
        KeyBinding::new(
            &format!("{m}-shift-o"),
            ToggleBookmarksPage,
            Some("BrowserPage"),
        ),
        KeyBinding::new("ctrl-tab", NextTabPage, Some("BrowserPage")),
        KeyBinding::new("ctrl-shift-tab", PrevTabPage, Some("BrowserPage")),
        KeyBinding::new("tab", BrowserTab, Some("BrowserPage")),
        KeyBinding::new("shift-tab", BrowserBackTab, Some("BrowserPage")),
        KeyBinding::new("escape", BrowserEscape, Some("Browser")),
        KeyBinding::new("escape", BrowserEscape, Some("BrowserPage")),
    ];
    if cfg!(target_os = "macos") {
        keys.push(KeyBinding::new(
            &format!("{m}-["),
            BackPage,
            Some("BrowserPage"),
        ));
        keys.push(KeyBinding::new(
            &format!("{m}-]"),
            ForwardPage,
            Some("BrowserPage"),
        ));
    }
    cx.bind_keys(keys);
}

pub(crate) enum BrowserEvent {
    /// A user-drawn annotation is ready to be attached to the current thread.
    SendAnnotation { path: PathBuf, prompt: String },
    /// The user wants the live floating preview over the chat.
    OpenFloating,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverlayKind {
    History,
    Bookmarks,
    Downloads,
    Inspector,
}

#[derive(Clone)]
struct AnnotationDraft {
    start: (f32, f32),
    current: (f32, f32),
    rect: Option<(f32, f32, f32, f32)>,
    dragging: bool,
    target: Option<serde_json::Value>,
    busy: bool,
    error: Option<String>,
}

impl AnnotationDraft {
    fn new() -> Self {
        Self {
            start: (0., 0.),
            current: (0., 0.),
            rect: None,
            dragging: false,
            target: None,
            busy: false,
            error: None,
        }
    }

    fn preview(&self) -> Option<(f32, f32, f32, f32)> {
        if let Some(rect) = self.rect {
            return Some(rect);
        }
        if !self.dragging {
            return None;
        }
        let rect = rect_between(self.start, self.current);
        (rect.2 >= 4. && rect.3 >= 4.).then_some(rect)
    }
}

fn rect_between(a: (f32, f32), b: (f32, f32)) -> (f32, f32, f32, f32) {
    let x = a.0.min(b.0);
    let y = a.1.min(b.1);
    (x, y, (a.0 - b.0).abs(), (a.1 - b.1).abs())
}

struct PagePress {
    x: f64,
    y: f64,
    button: &'static str,
    click_count: u32,
    moved: bool,
}

pub(crate) struct BrowserView {
    service: BrowserService,
    /// Focus for the browser chrome root; actions bubble up to its handlers.
    root_focus: FocusHandle,
    /// Focus for the page surface itself; key events here forward into CDP.
    page_focus: FocusHandle,
    address: Entity<Input>,
    find: Entity<Input>,
    note: Entity<Input>,
    dialog_prompt: Entity<Input>,
    _subscriptions: Vec<Subscription>,
    _poll: Task<()>,
    poll_wake: async_channel::Sender<()>,
    service_started: bool,
    page_visible: bool,
    surface_bounds: Rc<Cell<Option<Bounds<gpui::Pixels>>>>,
    frame: Option<std::sync::Arc<RenderImage>>,
    last_frame_seq: u64,
    ui: UiSnapshot,
    address_synced: String,
    address_dirty: bool,
    syncing_address: bool,
    dialog_synced: Option<String>,
    notice: Option<String>,
    error: Option<String>,
    overlay: Option<OverlayKind>,
    overlay_scroll: ScrollHandle,
    history_items: Vec<HistoryEntry>,
    bookmark_items: Vec<Bookmark>,
    inspect_info: Option<serde_json::Value>,
    inspect_mode: bool,
    annotation: Option<AnnotationDraft>,
    find_open: bool,
    find_no_match: bool,
    page_press: Option<PagePress>,
    last_hover_sent: Option<Instant>,
    last_viewport_sent: Option<(String, i32, i32)>,
    last_viewport_at: Option<Instant>,
    last_active_url: Option<String>,
    closed_tabs: Vec<String>,
    file_picker_open: bool,
    pending_file_pick: Option<(String, f64, f64)>,
}

impl EventEmitter<BrowserEvent> for BrowserView {}

impl EntityInputHandler for BrowserView {
    fn text_for_range(
        &mut self,
        _range: std::ops::Range<usize>,
        _adjusted_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.annotation.is_some() || self.inspect_mode || self.ui.dialog.is_some() {
            return;
        }
        // Enter, Tab and Backspace arrive through key bindings and key-down
        // handling; control characters from WM_CHAR must not be inserted.
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if text.is_empty() {
            return;
        }
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        self.service.text(tab, text);
        self.notice = None;
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        _new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        // IME composition is not echoed before commit; the committed result
        // arrives once through `replace_text_in_range`.
    }

    fn bounds_for_range(
        &mut self,
        _range: std::ops::Range<usize>,
        element_bounds: Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        self.annotation.is_none() && !self.inspect_mode && self.ui.dialog.is_none()
    }
}

impl Focusable for BrowserView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.page_focus.clone()
    }
}

impl BrowserView {
    pub(crate) fn new(
        service: BrowserService,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address = cx.new(|cx| {
            let mut input = Input::field("Address bar", "Search or enter URL", content(0.4), cx);
            input.set_font_size(12.);
            input
        });
        let find = cx.new(|cx| {
            let mut input = Input::field("Find in page", "Find in page", content(0.4), cx);
            input.set_font_size(12.);
            input
        });
        let note = cx.new(|cx| {
            let mut input = Input::field(
                "Annotation note",
                "Add a note for this annotation (optional)",
                content(0.4),
                cx,
            );
            input.set_font_size(12.);
            input
        });
        let dialog_prompt = cx.new(|cx| {
            let mut input = Input::field("Dialog prompt", "Prompt text", content(0.4), cx);
            input.set_font_size(12.);
            input
        });
        let mut subscriptions = Vec::new();
        subscriptions.push(cx.subscribe_in(
            &address,
            window,
            |this, _, _: &input::Submitted, window, cx| this.submit_address(window, cx),
        ));
        subscriptions.push(cx.subscribe_in(
            &address,
            window,
            |this, _, _: &input::Changed, _, _| {
                if !this.syncing_address {
                    this.address_dirty = true;
                }
            },
        ));
        subscriptions.push(
            cx.subscribe_in(&find, window, |this, _, _: &input::Changed, _, cx| {
                this.search_next(true, cx)
            }),
        );
        subscriptions.push(cx.subscribe_in(
            &find,
            window,
            |this, _, _: &input::Submitted, _, cx| this.search_next(true, cx),
        ));
        let (wake_tx, wake_rx) = async_channel::bounded(1);
        let mut view = Self {
            service,
            root_focus: cx.focus_handle(),
            page_focus: cx.focus_handle(),
            address,
            find,
            note,
            dialog_prompt,
            _subscriptions: subscriptions,
            _poll: cx.spawn(async move |_this, _cx| {}),
            poll_wake: wake_tx,
            service_started: false,
            page_visible: false,
            surface_bounds: Rc::new(Cell::new(None)),
            frame: None,
            last_frame_seq: 0,
            ui: UiSnapshot::default(),
            address_synced: String::new(),
            address_dirty: false,
            syncing_address: false,
            dialog_synced: None,
            notice: None,
            error: None,
            overlay: None,
            overlay_scroll: ScrollHandle::new(),
            history_items: Vec::new(),
            bookmark_items: Vec::new(),
            inspect_info: None,
            inspect_mode: false,
            annotation: None,
            find_open: false,
            find_no_match: false,
            page_press: None,
            last_hover_sent: None,
            last_viewport_sent: None,
            last_viewport_at: None,
            last_active_url: None,
            closed_tabs: Vec::new(),
            file_picker_open: false,
            pending_file_pick: None,
        };
        view.ui = view.service.ui_snapshot();
        view._poll = cx.spawn(async move |this, cx| {
            loop {
                let visible = this
                    .update(cx, |this, _| this.page_visible)
                    .unwrap_or(false);
                if !visible {
                    // Hidden pages stop polling; set_visible wakes this task.
                    if wake_rx.recv().await.is_err() {
                        break;
                    }
                    continue;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if visible && this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
            }
        });
        view
    }

    pub(crate) fn focus_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.page_focus, cx);
        cx.notify();
    }

    /// Called by the right panel whenever Browser is (or stops being) visible.
    pub(crate) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.page_visible == visible {
            return;
        }
        self.page_visible = visible;
        self.service
            .set_viewer_visible(BrowserViewer::Sidebar, visible);
        if visible {
            let _ = self.poll_wake.try_send(());
            if !self.service_started {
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

    fn retry(&mut self, cx: &mut Context<Self>) {
        self.service.dismiss_error();
        self.service_started = false;
        self.start_service(cx);
        cx.notify();
    }

    fn active_tab(&self) -> Option<&TabInfo> {
        self.ui
            .tabs
            .iter()
            .find(|tab| tab.active)
            .or_else(|| self.ui.tabs.first())
    }

    fn active_tab_id(&self) -> Option<String> {
        self.active_tab().map(|tab| tab.id.clone())
    }

    fn active_zoom(&self) -> f64 {
        self.active_tab().map(|tab| tab.zoom).unwrap_or(1.0)
    }

    fn surface_point(&self, position: gpui::Point<gpui::Pixels>) -> Option<(f32, f32)> {
        let bounds = self.surface_bounds.get()?;
        let x = (position.x - bounds.origin.x).as_f32();
        let y = (position.y - bounds.origin.y).as_f32();
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        (width > 1. && height > 1.)
            .then(|| (x.clamp(0., width.max(1.)), y.clamp(0., height.max(1.))))
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let snapshot = self.service.ui_snapshot();
        let state_changed = self.ui.running != snapshot.running
            || self.ui.launching != snapshot.launching
            || self.ui.browser_name != snapshot.browser_name
            || self.ui.browser_version != snapshot.browser_version
            || self.ui.error != snapshot.error
            || self.ui.tabs != snapshot.tabs
            || self.ui.active != snapshot.active
            || self.ui.downloads != snapshot.downloads
            || self.ui.dialog != snapshot.dialog;
        if state_changed {
            changed = true;
        }
        self.ui = snapshot;
        if self.page_visible
            && self.ui.running
            && let Some(frame) = self.service.latest_frame()
            && frame.sequence != self.last_frame_seq
        {
            self.install_frame(frame, cx);
            changed = true;
        }
        // Keep the address bar in step with the active tab unless the user is
        // editing it. URL changes also clear stale transient notices.
        let active = self.active_tab().cloned();
        let display_url = active
            .as_ref()
            .map(|tab| {
                if tab.url == "about:blank" {
                    String::new()
                } else {
                    tab.url.clone()
                }
            })
            .unwrap_or_default();
        let real_url = active.as_ref().map(|tab| tab.url.clone());
        if real_url != self.last_active_url {
            self.last_active_url = real_url;
            self.notice = None;
            if self.overlay == Some(OverlayKind::History) {
                self.history_items = self.service.history(None, 60);
            }
            changed = true;
        }
        if display_url != self.address_synced && !self.address_dirty {
            self.address_synced = display_url.clone();
            self.syncing_address = true;
            self.address
                .update(cx, |input, cx| input.set_text(display_url, cx));
            self.syncing_address = false;
        }
        // Prefill prompt() dialogs whenever a new dialog appears.
        let dialog_id = self.ui.dialog.as_ref().map(|dialog| dialog.id.clone());
        if dialog_id != self.dialog_synced {
            self.dialog_synced = dialog_id;
            if let Some(dialog) = &self.ui.dialog
                && dialog.kind == "prompt"
            {
                let default = dialog.default_prompt.clone();
                self.dialog_prompt
                    .update(cx, |input, cx| input.set_text(default, cx));
            }
            changed = true;
        }
        if state_changed && self.overlay == Some(OverlayKind::Bookmarks) {
            self.bookmark_items = self.service.bookmarks();
        }
        self.sync_viewport(cx);
        if let Some((tab, x, y)) = self.pending_file_pick.take() {
            self.open_file_picker(tab, x, y, cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn install_frame(&mut self, frame: std::sync::Arc<FramePixels>, cx: &mut Context<Self>) {
        self.last_frame_seq = frame.sequence;
        let (width, height) = (frame.width, frame.height);
        let pixels = match std::sync::Arc::try_unwrap(frame) {
            Ok(frame) => frame.pixels,
            Err(frame) => frame.pixels.clone(),
        };
        let Some(buffer) = image::RgbaImage::from_raw(width, height, pixels) else {
            return;
        };
        let next = std::sync::Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some(previous) = self.frame.replace(next) {
            cx.drop_image(previous, None);
        }
    }

    fn sync_viewport(&mut self, cx: &mut Context<Self>) {
        if !self.page_visible || !self.ui.running {
            return;
        }
        let Some(bounds) = self.surface_bounds.get() else {
            return;
        };
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        let width = bounds.size.width.as_f32().floor().max(0.) as i32;
        let height = bounds.size.height.as_f32().floor().max(0.) as i32;
        if width < 80 || height < 80 {
            return;
        }
        let key = (tab.clone(), width, height);
        if self.last_viewport_sent.as_ref() == Some(&key) {
            return;
        }
        let due = self
            .last_viewport_at
            .is_none_or(|at| at.elapsed() >= Duration::from_millis(90));
        if !due {
            return;
        }
        self.last_viewport_sent = Some(key);
        self.last_viewport_at = Some(Instant::now());
        let service = self.service.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.set_viewport(&tab, width as f64, height as f64) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.service.record_error(Some(error));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    // ------------------------------------------------------------------
    // Address bar, find, zoom and navigation
    // ------------------------------------------------------------------

    fn submit_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.address.read(cx).content.trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.address_dirty = false;
        self.notice = None;
        self.overlay = None;
        self.annotation = None;
        self.inspect_mode = false;
        window.focus(&self.page_focus, cx);
        let service = self.service.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.open_address(&text) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    log::error!("Browser navigation failed: {error}");
                    this.error = Some(error);
                } else {
                    this.error = None;
                    this.service_started = true;
                }
                this.tick(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.address.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        self.address.update(cx, |input, cx| {
            let end = input.content.len();
            input.select_range(0..end, cx);
        });
        cx.notify();
    }

    fn search_next(&mut self, forward: bool, cx: &mut Context<Self>) {
        let query = self.find.read(cx).content.to_string();
        if query.is_empty() {
            self.find_no_match = false;
            cx.notify();
            return;
        }
        let service = self.service.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.find_in_page(&query, forward, false) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(found) => {
                        this.find_no_match = !found;
                        this.error = None;
                    }
                    Err(error) => {
                        log::error!("Browser find failed: {error}");
                        this.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = !self.find_open;
        if self.find_open {
            let handle = self.find.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        } else {
            self.find_no_match = false;
            window.focus(&self.page_focus, cx);
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        self.find_no_match = false;
        self.find
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        window.focus(&self.page_focus, cx);
        cx.notify();
    }

    fn spawn_action(
        &mut self,
        cx: &mut Context<Self>,
        action: impl FnOnce(BrowserService) -> Result<(), String> + Send + 'static,
    ) {
        self.error = None;
        let service = self.service.clone();
        let work = cx
            .background_executor()
            .spawn(async move { action(service) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    log::error!("Browser action failed: {error}");
                    this.error = Some(error);
                }
                this.tick(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn select_tab(&mut self, tab_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.address_dirty = false;
        self.overlay = None;
        self.inspect_mode = false;
        self.annotation = None;
        window.focus(&self.page_focus, cx);
        self.spawn_action(cx, move |service| service.activate_tab(&tab_id));
    }

    fn close_tab(&mut self, tab_id: String, cx: &mut Context<Self>) {
        if let Some(tab) = self.ui.tabs.iter().find(|tab| tab.id == tab_id)
            && (tab.url.starts_with("http://") || tab.url.starts_with("https://"))
        {
            self.closed_tabs.push(tab.url.clone());
            if self.closed_tabs.len() > 20 {
                self.closed_tabs.remove(0);
            }
        }
        self.address_dirty = false;
        if self
            .annotation
            .as_ref()
            .is_some_and(|_| self.active_tab_id().as_deref() == Some(tab_id.as_str()))
        {
            self.annotation = None;
        }
        self.spawn_action(cx, move |service| service.close_tab(&tab_id));
    }

    fn new_tab(&mut self, cx: &mut Context<Self>) {
        self.address_dirty = false;
        self.overlay = None;
        self.inspect_mode = false;
        self.annotation = None;
        self.spawn_action(cx, |service| service.new_tab_ui());
    }

    fn reopen_tab(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.closed_tabs.pop() else {
            return;
        };
        self.spawn_action(cx, move |service| service.open_url_in_new_tab(&url));
    }

    fn go_back(&mut self, cx: &mut Context<Self>) {
        self.address_dirty = false;
        self.spawn_action(cx, |service| service.back());
    }

    fn go_forward(&mut self, cx: &mut Context<Self>) {
        self.address_dirty = false;
        self.spawn_action(cx, |service| service.forward());
    }

    fn reload_page(&mut self, cx: &mut Context<Self>) {
        self.address_dirty = false;
        self.spawn_action(cx, |service| service.reload());
    }

    fn stop_page(&mut self, cx: &mut Context<Self>) {
        self.spawn_action(cx, |service| service.stop());
    }

    fn step_zoom(&mut self, delta: f64, reset: bool, cx: &mut Context<Self>) {
        let target = if reset {
            1.0
        } else {
            self.active_zoom() + delta
        };
        self.spawn_action(cx, move |service| service.set_zoom(target));
    }

    fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab().cloned() else {
            return;
        };
        if !(tab.url.starts_with("http://") || tab.url.starts_with("https://")) {
            self.notice = Some("Only http and https pages can be bookmarked.".into());
            cx.notify();
            return;
        }
        match self.service.toggle_bookmark(&tab.url, &tab.title) {
            Ok(added) => {
                self.notice = Some(if added {
                    "Bookmarked this page.".into()
                } else {
                    "Removed bookmark.".into()
                });
                self.bookmark_items = self.service.bookmarks();
            }
            Err(error) => {
                log::error!("Browser bookmark failed: {error}");
                self.error = Some(error);
            }
        }
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Overlays: history, bookmarks, downloads, inspector
    // ------------------------------------------------------------------

    fn toggle_overlay(&mut self, kind: OverlayKind, cx: &mut Context<Self>) {
        if self.overlay == Some(kind) {
            self.overlay = None;
        } else {
            self.overlay = Some(kind);
            self.overlay_scroll = ScrollHandle::new();
            match kind {
                OverlayKind::History => self.history_items = self.service.history(None, 60),
                OverlayKind::Bookmarks => self.bookmark_items = self.service.bookmarks(),
                _ => {}
            }
        }
        cx.notify();
    }

    fn open_history_entry(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = None;
        self.address_dirty = false;
        self.inspect_mode = false;
        window.focus(&self.page_focus, cx);
        self.spawn_action(cx, move |service| service.open_address(&url));
    }

    fn remove_bookmark(&mut self, url: String, cx: &mut Context<Self>) {
        self.service.remove_bookmark(&url);
        self.bookmark_items = self.service.bookmarks();
        cx.notify();
    }

    fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.service.clear_history();
        self.history_items.clear();
        cx.notify();
    }

    fn open_download(&mut self, id: String, reveal: bool, cx: &mut Context<Self>) {
        match self.service.open_download(&id, reveal) {
            Ok(()) => {}
            Err(error) => {
                log::error!("Browser download failed: {error}");
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    fn open_downloads_folder(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.service.open_downloads_folder() {
            log::error!("Could not open the browser downloads folder: {error}");
            self.error = Some(error);
            cx.notify();
        }
    }

    fn cancel_download(&mut self, id: String, cx: &mut Context<Self>) {
        if let Err(error) = self.service.cancel_download(&id) {
            log::error!("Browser download cancellation failed: {error}");
            self.error = Some(error);
            cx.notify();
        }
    }

    // ------------------------------------------------------------------
    // Page input
    // ------------------------------------------------------------------

    fn page_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.page_focus, cx);
        cx.notify();
        let Some((sx, sy)) = self.surface_point(event.position) else {
            return;
        };
        if self.annotation.is_some() {
            if let Some(draft) = self.annotation.as_mut() {
                draft.start = (sx, sy);
                draft.current = (sx, sy);
                draft.rect = None;
                draft.target = None;
                draft.dragging = true;
                draft.error = None;
            }
            cx.notify();
            return;
        }
        if self.inspect_mode {
            self.inspect_at(sx, sy, cx);
            return;
        }
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        if self.ui.dialog.is_some() {
            self.notice = Some("Answer the JavaScript dialog first.".into());
            cx.notify();
            return;
        }
        let (button, label) = match event.button {
            MouseButton::Right => ("right", "right"),
            MouseButton::Middle => ("middle", "middle"),
            MouseButton::Left => ("left", "left"),
            _ => return,
        };
        let _ = button;
        self.page_press = Some(PagePress {
            x: sx as f64,
            y: sy as f64,
            button: label,
            click_count: event.click_count.max(1) as u32,
            moved: false,
        });
        self.service.mouse_down(
            tab,
            sx as f64,
            sy as f64,
            label,
            event.click_count.max(1) as u32,
            modifier_bits(&event.modifiers),
        );
    }

    fn page_mouse_up(
        &mut self,
        button: MouseButton,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.annotation.is_some() || self.inspect_mode {
            return;
        }
        let Some(press) = self.page_press.take() else {
            return;
        };
        let Some((sx, sy)) = self.surface_point(position) else {
            return;
        };
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        self.service.mouse_up(
            tab.clone(),
            sx as f64,
            sy as f64,
            press.button,
            press.click_count,
            0,
        );
        let is_click = !press.moved && press.button == "left" && button == MouseButton::Left;
        if is_click {
            // Clicking a real <input type=file> cannot open the OS picker from
            // headless Chromium, so the chrome opens it and injects the files.
            self.maybe_pick_files(tab, sx as f64, sy as f64, cx);
        }
    }

    fn maybe_pick_files(&mut self, tab: String, x: f64, y: f64, cx: &mut Context<Self>) {
        if self.file_picker_open {
            return;
        }
        let service = self.service.clone();
        let probe_tab = tab.clone();
        let probe = cx
            .background_executor()
            .spawn(async move { service.file_input_at_surface(&probe_tab, x, y) });
        cx.spawn(async move |this, cx| {
            let Ok(true) = probe.await else {
                return;
            };
            let _ = this.update(cx, |this, _| {
                this.pending_file_pick = Some((tab, x, y));
            });
        })
        .detach();
    }

    /// Runs on the UI thread (from `tick`) so the native file dialog can open.
    fn open_file_picker(&mut self, tab: String, x: f64, y: f64, cx: &mut Context<Self>) {
        if self.file_picker_open {
            return;
        }
        self.file_picker_open = true;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Upload files to the page".into()),
        });
        let service = self.service.clone();
        cx.spawn(async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => paths,
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.file_picker_open = false;
                        cx.notify();
                    });
                    return;
                }
            };
            let work = cx
                .background_executor()
                .spawn(async move { service.upload_files_at_surface(&tab, x, y, &paths) });
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.file_picker_open = false;
                match result {
                    Ok(message) => this.notice = Some(message),
                    Err(error) => {
                        log::error!("Browser file upload failed: {error}");
                        this.error = Some(format!("Upload failed: {error}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn page_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((sx, sy)) = self.surface_point(event.position) else {
            return;
        };
        if let Some(draft) = self.annotation.as_mut() {
            if draft.dragging && event.pressed_button == Some(MouseButton::Left) {
                draft.current = (sx, sy);
                cx.notify();
            }
            return;
        }
        if self.inspect_mode {
            return;
        }
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        let buttons = match event.pressed_button {
            Some(MouseButton::Left) => 1,
            Some(MouseButton::Right) => 2,
            Some(MouseButton::Middle) => 4,
            _ => 0,
        };
        if let Some(press) = self.page_press.as_mut()
            && ((sx - press.x as f32).abs() > 3. || (sy - press.y as f32).abs() > 3.)
        {
            press.moved = true;
        }
        let dragging = self.page_press.as_ref().is_some_and(|press| press.moved);
        if !dragging {
            let now = Instant::now();
            if self
                .last_hover_sent
                .is_some_and(|at| now.duration_since(at) < Duration::from_millis(24))
            {
                return;
            }
            self.last_hover_sent = Some(now);
        }
        self.service.mouse_move(tab, sx as f64, sy as f64, buttons);
    }

    fn page_wheel(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        if self.annotation.is_some() || self.inspect_mode {
            return;
        }
        let Some((sx, sy)) = self.surface_point(event.position) else {
            return;
        };
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        let (dx, dy) = wheel_cdp_delta(event.delta, event.modifiers.shift);
        if dx.abs() < 0.01 && dy.abs() < 0.01 {
            return;
        }
        cx.stop_propagation();
        self.service
            .wheel(tab, sx as f64, sy as f64, dx as f64, dy as f64);
    }

    fn page_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.annotation.is_some() || self.inspect_mode || self.ui.dialog.is_some() {
            return;
        }
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let mods = keystroke_modifiers(&keystroke.modifiers);
        // Bound shortcuts are dispatched as actions, never forwarded as text.
        if is_bound_browser_shortcut(keystroke) {
            return;
        }
        let ctrl_like = keystroke.modifiers.control || keystroke.modifiers.platform;
        if ctrl_like && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.service.text(tab, text);
            }
            cx.stop_propagation();
            return;
        }
        // Printable text is delivered by the platform text-input handler
        // (`EntityInputHandler::replace_text_in_range`, which receives
        // WM_CHAR and IME commits). Forwarding `key_char` here too would
        // insert every character twice.
        let mapped = match key {
            "enter" => "Enter",
            "backspace" => "Backspace",
            "delete" => "Delete",
            "insert" => "Insert",
            "home" => "Home",
            "end" => "End",
            "up" => "ArrowUp",
            "down" => "ArrowDown",
            "left" => "ArrowLeft",
            "right" => "ArrowRight",
            "pageup" => "PageUp",
            "pagedown" => "PageDown",
            _ => return,
        };
        self.service.key(tab, mapped.to_owned(), mods);
        cx.stop_propagation();
    }

    // ------------------------------------------------------------------
    // Annotations and inspector
    // ------------------------------------------------------------------

    fn start_annotation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_tab().is_none() {
            self.notice = Some("Open a page before annotating.".into());
            cx.notify();
            return;
        }
        if self.ui.dialog.is_some() {
            self.notice = Some("Answer the JavaScript dialog before annotating.".into());
            cx.notify();
            return;
        }
        self.overlay = None;
        self.inspect_mode = false;
        self.annotation = Some(AnnotationDraft::new());
        self.error = None;
        self.notice = None;
        window.focus(&self.page_focus, cx);
        cx.notify();
    }

    fn cancel_annotation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.annotation = None;
        self.note
            .update(cx, |input, cx| input.set_text(String::new(), cx));
        window.focus(&self.page_focus, cx);
        cx.notify();
    }

    fn annotation_mouse_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some((sx, sy)) = self.surface_point(event.position) else {
            return;
        };
        if let Some(draft) = self.annotation.as_mut() {
            draft.start = (sx, sy);
            draft.current = (sx, sy);
            draft.rect = None;
            draft.target = None;
            draft.dragging = true;
            draft.error = None;
        }
        cx.notify();
    }

    fn annotation_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((sx, sy)) = self.surface_point(event.position) else {
            return;
        };
        if let Some(draft) = self.annotation.as_mut()
            && draft.dragging
            && event.pressed_button == Some(MouseButton::Left)
        {
            draft.current = (sx, sy);
            cx.notify();
        }
    }

    fn annotation_mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some((sx, sy)) = self.surface_point(event.position) else {
            return;
        };
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        let Some(draft) = self.annotation.as_mut() else {
            return;
        };
        if !draft.dragging {
            return;
        }
        draft.dragging = false;
        draft.current = (sx, sy);
        let rect = rect_between(draft.start, (sx, sy));
        if rect.2 >= 6. && rect.3 >= 6. {
            draft.rect = Some(rect);
            draft.target = None;
            draft.error = None;
            cx.notify();
            return;
        }
        // A click without a drag selects the element under the pointer.
        draft.start = (sx, sy);
        draft.current = (sx, sy);
        let service = self.service.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.element_at_surface(&tab, sx as f64, sy as f64) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                let zoom = this.active_zoom() as f32;
                if let Some(draft) = this.annotation.as_mut() {
                    match result {
                        Ok(info) => {
                            let rect = &info["rect"];
                            let x = rect["x"].as_f64().unwrap_or(0.) as f32 * zoom;
                            let y = rect["y"].as_f64().unwrap_or(0.) as f32 * zoom;
                            let width = rect["width"].as_f64().unwrap_or(0.) as f32 * zoom;
                            let height = rect["height"].as_f64().unwrap_or(0.) as f32 * zoom;
                            if width >= 2. && height >= 2. {
                                draft.rect = Some((x, y, width, height));
                                draft.target = Some(info);
                                draft.error = None;
                            } else {
                                draft.error =
                                    Some("That element has no visible area to capture.".into());
                            }
                        }
                        Err(error) => draft.error = Some(error),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn send_annotation(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.annotation.clone() else {
            return;
        };
        let Some(rect) = draft.rect else {
            return;
        };
        if draft.busy {
            return;
        }
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        let zoom = self.active_zoom() as f32;
        let css_rect = (
            (rect.0 / zoom) as f64,
            (rect.1 / zoom) as f64,
            (rect.2 / zoom) as f64,
            (rect.3 / zoom) as f64,
        );
        let note = self.note.read(cx).content.trim().to_owned();
        let service = self.service.clone();
        if let Some(draft) = self.annotation.as_mut() {
            draft.busy = true;
            draft.error = None;
        }
        let work = cx
            .background_executor()
            .spawn(async move { service.annotate_region(&tab, css_rect, &note) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(annotation) => {
                        let prompt = annotation_prompt(&annotation);
                        let path = PathBuf::from(&annotation.path);
                        this.annotation = None;
                        this.note
                            .update(cx, |input, cx| input.set_text(String::new(), cx));
                        this.notice = Some("Annotation added to the chat composer.".into());
                        cx.emit(BrowserEvent::SendAnnotation { path, prompt });
                    }
                    Err(error) => {
                        if let Some(draft) = this.annotation.as_mut() {
                            draft.busy = false;
                            draft.error = Some(error);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn toggle_inspect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspect_mode {
            self.inspect_mode = false;
        } else if self.active_tab().is_none() {
            self.notice = Some("Open a page before inspecting.".into());
        } else {
            self.annotation = None;
            self.overlay = None;
            self.inspect_mode = true;
            window.focus(&self.page_focus, cx);
        }
        cx.notify();
    }

    fn inspect_at(&mut self, sx: f32, sy: f32, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab_id() else {
            return;
        };
        self.inspect_mode = false;
        let service = self.service.clone();
        let work = cx
            .background_executor()
            .spawn(async move { service.inspect_at_surface(&tab, sx as f64, sy as f64) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(info) => {
                        this.inspect_info = Some(info);
                        this.overlay = Some(OverlayKind::Inspector);
                    }
                    Err(error) => {
                        log::error!("Browser inspect failed: {error}");
                        this.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn dismiss_dialog(&mut self, action: &'static str, cx: &mut Context<Self>) {
        let prompt = if action == "accept"
            && self
                .ui
                .dialog
                .as_ref()
                .is_some_and(|dialog| dialog.kind == "prompt")
        {
            Some(self.dialog_prompt.read(cx).content.to_string())
        } else {
            None
        };
        self.spawn_action(cx, move |service| {
            service.respond_dialog(action, prompt.as_deref())
        });
    }

    // ------------------------------------------------------------------
    // Rendering helpers
    // ------------------------------------------------------------------

    fn page_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let bounds_slot = self.surface_bounds.clone();
        let input_view = cx.entity();
        let input_focus = self.page_focus.clone();
        let surface_measure = canvas(
            move |bounds, _, _| bounds_slot.set(Some(bounds)),
            move |bounds, _, window, cx| {
                // Register this view as the platform text input target so
                // WM_CHAR/IME commits reach the page (not just GPUI key-down
                // handlers), matching the address bar behaviour.
                window.handle_input(
                    &input_focus,
                    ElementInputHandler::new(bounds, input_view.clone()),
                    cx,
                );
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let focused = self.page_focus.is_focused(window);
        let page_content: AnyElement = if let Some(frame) = &self.frame {
            img(ImageSource::Render(frame.clone()))
                .size_full()
                .object_fit(ObjectFit::Fill)
                .into_any_element()
        } else {
            self.empty_surface(cx)
        };

        let annotation = self.annotation.clone();
        let inspect_mode = self.inspect_mode;
        let dialog_open = self.ui.dialog.is_some();
        let mut surface = div()
            .id("browser-page-surface")
            .debug_selector(|| "browser-page-surface".into())
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(background_base())
            .track_focus(&self.page_focus)
            .key_context("BrowserPage")
            .cursor(if annotation.is_some() || inspect_mode {
                CursorStyle::Crosshair
            } else {
                CursorStyle::Arrow
            })
            .when(focused, |d| {
                d.border_1().border_color(picked_accent().opacity(0.35))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, window, cx| this.page_mouse_down(event, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event, window, cx| this.page_mouse_down(event, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event, window, cx| this.page_mouse_down(event, window, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.page_mouse_up(MouseButton::Left, event.position, cx)
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.page_mouse_up(MouseButton::Right, event.position, cx)
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| {
                    this.page_mouse_up(MouseButton::Left, event.position, cx)
                }),
            )
            .on_mouse_move(cx.listener(|this, event, _, cx| this.page_mouse_move(event, cx)))
            .on_scroll_wheel(cx.listener(|this, event, _, cx| this.page_wheel(event, cx)))
            .on_key_down(
                cx.listener(|this, event, window, cx| this.page_key_down(event, window, cx)),
            )
            .child(page_content)
            .child(surface_measure);

        if let Some(draft) = &annotation {
            let accent = picked_accent();
            surface = surface.child(
                div()
                    .id("browser-annotation-layer")
                    .debug_selector(|| "browser-annotation-layer".into())
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(black(0.28))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.annotation_mouse_down(event, cx)
                        }),
                    )
                    .on_mouse_move(
                        cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                            this.annotation_mouse_move(event, cx)
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseUpEvent, _, cx| {
                            this.annotation_mouse_up(event, cx)
                        }),
                    )
                    .when_some(draft.preview(), |d, (x, y, w, h)| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(x))
                                .top(px(y))
                                .w(px(w))
                                .h(px(h))
                                .rounded(px(3.))
                                .bg(accent.opacity(0.14))
                                .border_2()
                                .border_color(accent)
                                .shadow(vec![
                                    gpui::BoxShadow::new(px(0.), px(4.), black(0.35))
                                        .blur_radius(px(18.)),
                                ]),
                        )
                    })
                    .when(draft.rect.is_none() && !draft.dragging, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(12.))
                                .left(px(12.))
                                .right(px(12.))
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .px(px(10.))
                                        .py(px(5.))
                                        .rounded_full()
                                        .bg(black(0.72))
                                        .text_color(white(0.96))
                                        .text_size(px(11.))
                                        .child(
                                            "Drag a region, or click an element to select it. Esc cancels.",
                                        ),
                                ),
                        )
                    }),
            );

            // The action panel sits above the dim layer and owns its inputs.
            let has_rect = draft.rect.is_some();
            let busy = draft.busy;
            let can_send = has_rect && !busy && !dialog_open;
            let size_label = draft
                .rect
                .map(|(_, _, w, h)| format!("{:.0} × {:.0} px", w, h))
                .unwrap_or_else(|| "No region selected".into());
            let target_label = draft.target.as_ref().map(|target| {
                let tag = target["tag"].as_str().unwrap_or("element");
                let name = target["name"].as_str().unwrap_or("");
                let text = target["text"].as_str().unwrap_or("");
                let label = if !name.is_empty() { name } else { text };
                if label.is_empty() {
                    format!("<{tag}>")
                } else {
                    format!("<{tag}> \"{}\"", truncate(label, 46))
                }
            });
            surface = surface.child(
                div()
                    .id("browser-annotation-panel")
                    .debug_selector(|| "browser-annotation-panel".into())
                    .occlude()
                    .absolute()
                    .left(px(10.))
                    .right(px(10.))
                    .bottom(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .p(px(10.))
                    .rounded(px(12.))
                    .bg(floating_fill())
                    .border_1()
                    .border_color(picked_accent().opacity(0.45))
                    .shadow(vec![
                        gpui::BoxShadow::new(px(0.), px(10.), black(0.28)).blur_radius(px(28.)),
                    ])
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon("browser-crop", 14.).text_color(picked_accent()))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(content(0.96))
                                    .child("Annotate page"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(content(0.55))
                                    .child(size_label),
                            )
                            .when_some(target_label, |d, label| {
                                d.child(
                                    div()
                                        .max_w(px(220.))
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(picked_accent())
                                        .child(label),
                                )
                            }),
                    )
                    .when_some(draft.error.clone(), |d, error| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .text_color(tint(0xff6467, 0.95))
                                .child(error),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(28.))
                                    .px(px(8.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .bg(content(0.06))
                                    .border_1()
                                    .border_color(content(0.1))
                                    .child(self.note.clone()),
                            )
                            .child(
                                div()
                                    .id("browser-annotation-send")
                                    .debug_selector(|| "browser-annotation-send".into())
                                    .role(Role::Button)
                                    .aria_label("Send annotation to chat")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .h(px(28.))
                                    .px(px(10.))
                                    .rounded_md()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(can_send, |d| {
                                        d.cursor_pointer()
                                            .bg(picked_accent())
                                            .text_color(white(0.98))
                                            .hover(|s| s.opacity(0.92))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.send_annotation(cx)
                                            }))
                                    })
                                    .when(!can_send, |d| {
                                        d.bg(content(0.08)).text_color(content(0.35))
                                    })
                                    .child(if busy {
                                        "Capturing…".to_owned()
                                    } else {
                                        "Send to chat".to_owned()
                                    }),
                            )
                            .child(
                                div()
                                    .id("browser-annotation-cancel")
                                    .role(Role::Button)
                                    .aria_label("Cancel annotation")
                                    .cursor_pointer()
                                    .h(px(28.))
                                    .px(px(9.))
                                    .flex()
                                    .items_center()
                                    .rounded_md()
                                    .text_size(px(12.))
                                    .text_color(content(0.75))
                                    .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.cancel_annotation(window, cx)
                                    }))
                                    .child("Cancel"),
                            ),
                    ),
            );
        } else if inspect_mode {
            surface = surface.child(
                div()
                    .id("browser-inspect-layer")
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .cursor(CursorStyle::Crosshair)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, cx| {
                            if let Some((sx, sy)) = this.surface_point(event.position) {
                                this.inspect_at(sx, sy, cx);
                            }
                        }),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(12.))
                            .left(px(12.))
                            .right(px(12.))
                            .flex()
                            .justify_center()
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded_full()
                                    .bg(black(0.72))
                                    .text_color(white(0.96))
                                    .text_size(px(11.))
                                    .child("Click an element to inspect it. Esc cancels."),
                            ),
                    ),
            );
        }
        surface.into_any_element()
    }

    fn empty_surface(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let error = self.ui.error.clone().or_else(|| self.error.clone());
        let launching = self.ui.launching;
        let running = self.ui.running;
        let mut body = div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .px(px(24.))
            .text_align(gpui::TextAlign::Center);
        if launching || (self.service_started && !running && error.is_none()) {
            body = body
                .child(crate::right_panel::spinner("browser-launching", "loader-03", 22.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.9))
                        .child("Starting the integrated browser…"),
                )
                .child(
                    div()
                        .max_w(px(280.))
                        .text_size(px(11.))
                        .text_color(content(0.5))
                        .child("Launching an isolated Edge/Chrome engine. Your everyday browser profile is never touched."),
                );
        } else if let Some(error) = error {
            body = body
                .child(icon("alert-circle", 24.).text_color(tint(0xff6467, 0.95)))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.92))
                        .child("The browser could not start"),
                )
                .child(
                    div()
                        .max_w(px(340.))
                        .text_size(px(11.))
                        .text_color(content(0.62))
                        .child(error),
                )
                .child(
                    div()
                        .id("browser-retry")
                        .debug_selector(|| "browser-retry".into())
                        .role(Role::Button)
                        .cursor_pointer()
                        .mt(px(2.))
                        .px(px(12.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .rounded_md()
                        .bg(picked_accent())
                        .text_color(white(0.98))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .on_click(cx.listener(|this, _, _, cx| this.retry(cx)))
                        .child("Retry"),
                );
        } else {
            body = body
                .child(icon("globe", 26.).text_color(picked_accent()))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(content(0.92))
                        .child("Integrated browser"),
                )
                .child(
                    div()
                        .max_w(px(300.))
                        .text_size(px(11.))
                        .text_color(content(0.55))
                        .child("Enter an address above, or let the agent browse with the browser_* tools. Pages, uploads and downloads stay in an isolated profile."),
                );
        }
        body.into_any_element()
    }

    fn tab_strip(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tabs = self.ui.tabs.clone();
        let active_id = self.ui.active.clone();
        let tab_elements: Vec<AnyElement> = tabs
            .iter()
            .enumerate()
            .map(|(ix, tab)| {
                let is_active = active_id.as_deref() == Some(tab.id.as_str()) || tab.active;
                let title = tab_title(tab);
                let tab_id = tab.id.clone();
                let close_id = tab.id.clone();
                div()
                    .id(("browser-tab", ix))
                    .debug_selector(move || format!("browser-tab-{ix}"))
                    .role(Role::Button)
                    .aria_label(format!("Tab: {title}"))
                    .flex_1()
                    .min_w(px(48.))
                    .max_w(px(190.))
                    .h(px(24.))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(7.))
                    .border_1()
                    .cursor_pointer()
                    .text_size(px(11.))
                    .when(is_active, |d| {
                        d.bg(content(0.11))
                            .border_color(content(0.14))
                            .text_color(content(0.96))
                    })
                    .when(!is_active, |d| {
                        d.bg(content(0.035))
                            .border_color(content(0.05))
                            .text_color(content(0.6))
                            .hover(|s| s.bg(content(0.07)).text_color(content(0.9)))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_tab(tab_id.clone(), window, cx)
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(tab.loading, |d| d.text_color(picked_accent()))
                            .child(title),
                    )
                    .child(
                        div()
                            .id(("browser-tab-close", ix))
                            .role(Role::Button)
                            .aria_label("Close tab")
                            .flex_shrink_0()
                            .size(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.))
                            .hover(|s| s.bg(content(0.14)).text_color(content(1.)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(close_id.clone(), cx);
                            }))
                            .child(icon("close", 10.).text_color(content(0.5))),
                    )
                    .into_any_element()
            })
            .collect();
        let downloading = self
            .ui
            .downloads
            .iter()
            .any(|download| download.state == "inProgress");
        div()
            .id("browser-tab-strip")
            .debug_selector(|| "browser-tab-strip".into())
            .h(px(32.))
            .flex_shrink_0()
            .w_full()
            .px(px(5.))
            .flex()
            .items_center()
            .gap(px(2.))
            .border_b_1()
            .border_color(content(0.05))
            .child(
                div()
                    .flex_1()
                    .min_w(px(24.))
                    .h(px(24.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .overflow_hidden()
                    .children(tab_elements),
            )
            .child(
                chrome_button("browser-new-tab", "New tab", "plus", true)
                    .on_click(cx.listener(|this, _, _, cx| this.new_tab(cx))),
            )
            .child(
                chrome_button(
                    "browser-open-pip",
                    "Open floating live preview (Ctrl+Alt+P)",
                    "browser-pip",
                    true,
                )
                .on_click(cx.listener(|_, _, _, cx| {
                    cx.emit(BrowserEvent::OpenFloating);
                })),
            )
            .child(
                div()
                    .relative()
                    .child(
                        chrome_button("browser-downloads", "Downloads", "browser-download", true)
                            .when(self.overlay == Some(OverlayKind::Downloads), |d| {
                                d.bg(content(0.12))
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_overlay(OverlayKind::Downloads, cx)
                            })),
                    )
                    .when(downloading || !self.ui.downloads.is_empty(), |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(2.))
                                .right(px(2.))
                                .size(px(5.))
                                .rounded_full()
                                .when(downloading, |dot| dot.bg(picked_accent()))
                                .when(!downloading, |dot| dot.bg(content(0.45))),
                        )
                    }),
            )
            .child(
                chrome_button(
                    "browser-annotate",
                    "Annotate a region or element and send it to this chat",
                    "browser-crop",
                    self.active_tab().is_some(),
                )
                .when(self.annotation.is_some(), |d| {
                    d.bg(picked_accent().opacity(0.22))
                        .border_1()
                        .border_color(picked_accent())
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.annotation.is_some() {
                        this.cancel_annotation(window, cx);
                    } else {
                        this.start_annotation(window, cx);
                    }
                })),
            )
            .child(
                chrome_button(
                    "browser-inspect",
                    "Inspect element",
                    "code",
                    self.active_tab().is_some(),
                )
                .when(
                    self.inspect_mode || self.overlay == Some(OverlayKind::Inspector),
                    |d| d.bg(content(0.12)),
                )
                .on_click(cx.listener(|this, _, window, cx| this.toggle_inspect(window, cx))),
            )
            .child(
                chrome_button("browser-history", "History", "clock", true)
                    .when(self.overlay == Some(OverlayKind::History), |d| {
                        d.bg(content(0.12))
                    })
                    .on_click(
                        cx.listener(|this, _, _, cx| this.toggle_overlay(OverlayKind::History, cx)),
                    ),
            )
            .child(
                chrome_button("browser-bookmarks", "Bookmarks", "star", true)
                    .when(self.overlay == Some(OverlayKind::Bookmarks), |d| {
                        d.bg(content(0.12))
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_overlay(OverlayKind::Bookmarks, cx)
                    })),
            )
            .into_any_element()
    }

    fn navigation_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.active_tab().cloned();
        let running = self.ui.running;
        let can_back = tab.as_ref().is_some_and(|tab| tab.can_go_back);
        let can_forward = tab.as_ref().is_some_and(|tab| tab.can_go_forward);
        let loading = tab.as_ref().is_some_and(|tab| tab.loading);
        let bookmarked = tab
            .as_ref()
            .is_some_and(|tab| self.service.is_bookmarked(&tab.url));
        let address_wrap = div()
            .flex_1()
            .min_w(px(80.))
            .h(px(26.))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(px(8.))
            .bg(content(0.06))
            .border_1()
            .border_color(content(0.09))
            .child(self.address.clone());
        div()
            .id("browser-nav-bar")
            .debug_selector(|| "browser-nav-bar".into())
            .h(px(36.))
            .flex_shrink_0()
            .w_full()
            .px(px(5.))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                chrome_button("browser-back", "Back", "arrow-left", can_back)
                    .on_click(cx.listener(|this, _, _, cx| this.go_back(cx))),
            )
            .child(
                chrome_button("browser-forward", "Forward", "browser-forward", can_forward)
                    .on_click(cx.listener(|this, _, _, cx| this.go_forward(cx))),
            )
            .when(!loading, |d| {
                d.child(
                    chrome_button("browser-reload", "Reload", "refresh-cw", running)
                        .on_click(cx.listener(|this, _, _, cx| this.reload_page(cx))),
                )
            })
            .when(loading, |d| {
                d.child(
                    chrome_button("browser-stop", "Stop loading", "close", true)
                        .on_click(cx.listener(|this, _, _, cx| this.stop_page(cx))),
                )
            })
            .child(address_wrap)
            .child(
                chrome_button(
                    "browser-bookmark-toggle",
                    "Bookmark this page",
                    if bookmarked { "star-filled" } else { "star" },
                    running && tab.is_some(),
                )
                .when(bookmarked, |d| d.bg(picked_accent().opacity(0.16)))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_bookmark(cx))),
            )
            .child(
                chrome_button("browser-find", "Find in page", "search", true)
                    .when(self.find_open, |d| d.bg(content(0.12)))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_find(window, cx))),
            )
            .into_any_element()
    }

    fn find_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("browser-find-bar")
            .h(px(32.))
            .flex_shrink_0()
            .w_full()
            .px(px(6.))
            .flex()
            .items_center()
            .gap(px(5.))
            .border_b_1()
            .border_color(content(0.05))
            .bg(content(0.025))
            .child(icon("search", 13.).text_color(content(0.5)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(80.))
                    .h(px(24.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(content(0.06))
                    .child(self.find.clone()),
            )
            .when(self.find_no_match, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(tint(0xff6467, 0.95))
                        .child("No matches"),
                )
            })
            .child(
                div()
                    .id("browser-find-next")
                    .role(Role::Button)
                    .aria_label("Next match")
                    .cursor_pointer()
                    .px(px(7.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .text_size(px(11.))
                    .text_color(content(0.75))
                    .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                    .on_click(cx.listener(|this, _, _, cx| this.search_next(true, cx)))
                    .child("Next"),
            )
            .child(
                chrome_button("browser-find-close", "Close find", "close", true)
                    .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
            )
            .into_any_element()
    }

    fn dialog_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(dialog) = self.ui.dialog.clone() else {
            return div().into_any_element();
        };
        let amber = tint(0xffb900, 0.95);
        let mut bar = div()
            .id("browser-dialog-bar")
            .debug_selector(|| "browser-dialog-bar".into())
            .flex_shrink_0()
            .w_full()
            .px(px(8.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .bg(amber.opacity(0.12))
            .border_b_1()
            .border_color(amber.opacity(0.3))
            .child(icon("alert-circle", 14.).text_color(amber))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(amber)
                            .child(format!("JavaScript {} dialog", dialog.kind)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(content(0.92))
                            .child(dialog.message.clone()),
                    ),
            );
        if dialog.kind == "prompt" {
            bar = bar.child(
                div()
                    .w(px(150.))
                    .h(px(24.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(content(0.08))
                    .border_1()
                    .border_color(content(0.12))
                    .child(self.dialog_prompt.clone()),
            );
        }
        bar.child(
            pill_button("browser-dialog-dismiss", "Dismiss")
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_dialog("dismiss", cx))),
        )
        .child(
            pill_button("browser-dialog-accept", "Accept")
                .bg(picked_accent())
                .text_color(white(0.98))
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_dialog("accept", cx))),
        )
        .into_any_element()
    }

    fn error_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(error) = self.ui.error.clone().or_else(|| self.error.clone()) else {
            return div().into_any_element();
        };
        let red = tint(0xff6467, 0.95);
        div()
            .id("browser-error-bar")
            .flex_shrink_0()
            .w_full()
            .px(px(8.))
            .py(px(5.))
            .flex()
            .items_center()
            .gap(px(6.))
            .bg(red.opacity(0.1))
            .border_b_1()
            .border_color(red.opacity(0.25))
            .child(icon("alert-circle", 13.).text_color(red))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(content(0.9))
                    .child(error),
            )
            .child(
                chrome_button("browser-error-dismiss", "Dismiss error", "close", true).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.error = None;
                        this.service.dismiss_error();
                        cx.notify();
                    }),
                ),
            )
            .into_any_element()
    }

    fn status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.active_tab().cloned();
        let zoom = tab.as_ref().map(|tab| tab.zoom).unwrap_or(1.0);
        let status = if let Some(notice) = &self.notice {
            notice.clone()
        } else if self.ui.launching {
            "Starting browser…".into()
        } else if let Some(tab) = &tab {
            if tab.loading {
                format!("Loading {}…", tab_title(tab))
            } else if tab.url.is_empty() || tab.url == "about:blank" {
                self.ui
                    .browser_name
                    .as_ref()
                    .map(|name| format!("{name} · isolated profile"))
                    .unwrap_or_else(|| "Isolated profile".into())
            } else {
                tab.url.clone()
            }
        } else {
            self.ui
                .browser_name
                .as_ref()
                .map(|name| format!("{name} · isolated profile"))
                .unwrap_or_else(|| "Ready".into())
        };
        let busy = tab.as_ref().is_some_and(|tab| tab.loading);
        div()
            .id("browser-status-bar")
            .debug_selector(|| "browser-status-bar".into())
            .h(px(24.))
            .flex_shrink_0()
            .w_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .border_t_1()
            .border_color(content(0.05))
            .when(busy, |d| {
                d.child(crate::right_panel::spinner(
                    "browser-loading",
                    "loader-03",
                    11.,
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(10.))
                    .text_color(if self.notice.is_some() {
                        content(0.72)
                    } else {
                        content(0.45)
                    })
                    .child(status),
            )
            .child(
                chrome_button(
                    "browser-zoom-out",
                    "Zoom out",
                    "minus",
                    running_or_tab(tab.as_ref()),
                )
                .on_click(cx.listener(|this, _, _, cx| this.step_zoom(-0.1, false, cx))),
            )
            .child(
                div()
                    .id("browser-zoom-reset")
                    .role(Role::Button)
                    .aria_label("Reset zoom")
                    .cursor_pointer()
                    .h(px(20.))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .text_size(px(10.))
                    .text_color(content(0.6))
                    .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
                    .on_click(cx.listener(|this, _, _, cx| this.step_zoom(0., true, cx)))
                    .child(format!("{}%", (zoom * 100.0).round() as i64)),
            )
            .child(
                chrome_button(
                    "browser-zoom-in",
                    "Zoom in",
                    "plus",
                    running_or_tab(tab.as_ref()),
                )
                .on_click(cx.listener(|this, _, _, cx| this.step_zoom(0.1, false, cx))),
            )
            .into_any_element()
    }

    fn overlay_panel(&mut self, kind: OverlayKind, cx: &mut Context<Self>) -> AnyElement {
        let header = match kind {
            OverlayKind::History => "History",
            OverlayKind::Bookmarks => "Bookmarks",
            OverlayKind::Downloads => "Downloads",
            OverlayKind::Inspector => "Inspect element",
        };
        let mut panel = div()
            .id("browser-overlay-panel")
            .debug_selector(|| "browser-overlay-panel".into())
            .occlude()
            .absolute()
            .top(px(4.))
            .left(px(6.))
            .right(px(6.))
            .max_h(px(300.))
            .flex()
            .flex_col()
            .rounded(px(10.))
            .bg(floating_fill())
            .border_1()
            .border_color(content(0.12))
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(10.), black(0.22)).blur_radius(px(26.)),
            ])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .h(px(32.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(content(0.06))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.92))
                            .child(header),
                    ),
            );
        let body: AnyElement = match kind {
            OverlayKind::History => {
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .px(px(8.))
                        .h(px(28.))
                        .flex_shrink_0()
                        .child(
                            pill_button("browser-history-clear", "Clear history")
                                .on_click(cx.listener(|this, _, _, cx| this.clear_history(cx))),
                        ),
                );
                let items = self.history_items.clone();
                if items.is_empty() {
                    empty_overlay("No history yet.".into())
                } else {
                    div()
                        .id("browser-history-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.overlay_scroll)
                        .py(px(4.))
                        .children(items.into_iter().enumerate().map(|(ix, entry)| {
                            let url = entry.url.clone();
                            let title = if entry.title.trim().is_empty() {
                                entry.url.clone()
                            } else {
                                entry.title.clone()
                            };
                            overlay_row(
                                ("browser-history-item", ix),
                                truncate(&title, 80),
                                truncate(&entry.url, 100),
                                Some("clock"),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_history_entry(url.clone(), window, cx)
                            }))
                            .into_any_element()
                        }))
                        .into_any_element()
                }
            }
            OverlayKind::Bookmarks => {
                let items = self.bookmark_items.clone();
                if items.is_empty() {
                    empty_overlay("No bookmarks yet. Use the star in the address bar.".into())
                } else {
                    div()
                        .id("browser-bookmarks-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.overlay_scroll)
                        .py(px(4.))
                        .children(items.into_iter().enumerate().map(|(ix, bookmark)| {
                            let url = bookmark.url.clone();
                            let remove_url = bookmark.url.clone();
                            let title = if bookmark.title.trim().is_empty() {
                                bookmark.url.clone()
                            } else {
                                bookmark.title.clone()
                            };
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .pr(px(6.))
                                .child(
                                    overlay_row(
                                        ("browser-bookmark-item", ix),
                                        truncate(&title, 80),
                                        truncate(&bookmark.url, 100),
                                        Some("star-filled"),
                                    )
                                    .flex_1()
                                    .on_click(cx.listener(
                                        move |this, _, window, cx| {
                                            this.open_history_entry(url.clone(), window, cx)
                                        },
                                    )),
                                )
                                .child(
                                    chrome_button(
                                        "browser-bookmark-remove",
                                        "Remove bookmark",
                                        "trash",
                                        true,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.remove_bookmark(remove_url.clone(), cx)
                                        },
                                    )),
                                )
                                .into_any_element()
                        }))
                        .into_any_element()
                }
            }
            OverlayKind::Downloads => {
                let downloads = self.ui.downloads.clone();
                let footer = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(5.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(content(0.06))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.))
                            .text_color(content(0.45))
                            .child(self.ui.downloads_dir.clone()),
                    )
                    .child(
                        pill_button("browser-open-downloads-folder", "Open folder")
                            .on_click(cx.listener(|this, _, _, cx| this.open_downloads_folder(cx))),
                    );
                let list: AnyElement = if downloads.is_empty() {
                    empty_overlay("No downloads yet.".into())
                } else {
                    div()
                        .id("browser-downloads-list")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&self.overlay_scroll)
                        .py(px(4.))
                        .children(downloads.into_iter().enumerate().map(|(ix, download)| {
                            let percent = if download.total > 0 {
                                ((download.received as f64 / download.total as f64) * 100.0)
                                    .clamp(0.0, 100.0) as f32
                            } else if download.state == "completed" {
                                100.0
                            } else {
                                12.0
                            };
                            let state_color = match download.state.as_str() {
                                "completed" => tint(0x6ee7b7, 0.95),
                                "canceled" => tint(0xff6467, 0.9),
                                _ => picked_accent(),
                            };
                            let status_text = match download.state.as_str() {
                                "completed" => format!(
                                    "{} · {}",
                                    download.filename,
                                    human_bytes(download.total.max(download.received))
                                ),
                                "canceled" => format!("{} · Canceled", download.filename),
                                _ => format!(
                                    "{} · {} / {}",
                                    download.filename,
                                    human_bytes(download.received),
                                    if download.total > 0 {
                                        human_bytes(download.total)
                                    } else {
                                        "?".into()
                                    }
                                ),
                            };
                            let open_id = download.id.clone();
                            let folder_id = download.id.clone();
                            let cancel_id = download.id.clone();
                            div()
                                .id(("browser-download-item", ix))
                                .px(px(10.))
                                .py(px(5.))
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(11.))
                                                .text_color(content(0.9))
                                                .child(status_text),
                                        )
                                        .when(download.state == "completed", |d| {
                                            d.child(
                                                pill_button(("browser-download-open", ix), "Open")
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.open_download(
                                                                open_id.clone(),
                                                                false,
                                                                cx,
                                                            )
                                                        },
                                                    )),
                                            )
                                            .child(
                                                pill_button(
                                                    ("browser-download-folder", ix),
                                                    "Folder",
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_download(folder_id.clone(), true, cx)
                                                })),
                                            )
                                        })
                                        .when(download.state == "inProgress", |d| {
                                            d.child(
                                                pill_button(
                                                    ("browser-download-cancel", ix),
                                                    "Cancel",
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.cancel_download(cancel_id.clone(), cx)
                                                })),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .h(px(3.))
                                        .w_full()
                                        .rounded_full()
                                        .bg(content(0.08))
                                        .child(
                                            div()
                                                .h(px(3.))
                                                .w(gpui::relative(percent / 100.0))
                                                .rounded_full()
                                                .bg(state_color),
                                        ),
                                )
                                .into_any_element()
                        }))
                        .into_any_element()
                };
                panel = panel.child(list).child(footer);
                return panel.into_any_element();
            }
            OverlayKind::Inspector => {
                let Some(info) = self.inspect_info.clone() else {
                    return panel
                        .child(empty_overlay(
                            "Click the inspect button, then choose an element on the page.".into(),
                        ))
                        .into_any_element();
                };
                let tag = info["tag"].as_str().unwrap_or("element");
                let selector = info["selector"].as_str().unwrap_or("");
                let role = info["role"].as_str().unwrap_or("");
                let name = info["name"].as_str().unwrap_or("");
                let text = info["text"].as_str().unwrap_or("");
                let value = info["value"].as_str().unwrap_or("");
                let outer = info["outerHTML"].as_str().unwrap_or("");
                let rect = &info["rect"];
                let rect_label = format!(
                    "x={:.0} y={:.0} w={:.0} h={:.0}",
                    rect["x"].as_f64().unwrap_or(0.),
                    rect["y"].as_f64().unwrap_or(0.),
                    rect["width"].as_f64().unwrap_or(0.),
                    rect["height"].as_f64().unwrap_or(0.)
                );
                let line = |label: &'static str, value: String| {
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_size(px(11.))
                        .child(
                            div()
                                .w(px(56.))
                                .flex_shrink_0()
                                .text_color(content(0.45))
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(content(0.9))
                                .child(value),
                        )
                        .into_any_element()
                };
                let mut lines = vec![
                    line("Element", format!("<{tag}>")),
                    line("Selector", selector.to_owned()),
                ];
                if !role.is_empty() {
                    lines.push(line("Role", role.to_owned()));
                }
                if !name.is_empty() {
                    lines.push(line("Name", name.to_owned()));
                }
                if !value.is_empty() {
                    lines.push(line("Value", truncate(value, 120)));
                }
                if !text.is_empty() {
                    lines.push(line("Text", truncate(text, 160)));
                }
                lines.push(line("Box", rect_label));
                if !outer.is_empty() {
                    lines.push(line("HTML", truncate(outer, 320)));
                }
                div()
                    .id("browser-inspector-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.overlay_scroll)
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .children(lines)
                    .into_any_element()
            }
        };
        panel.child(body).into_any_element()
    }
}

fn running_or_tab(tab: Option<&TabInfo>) -> bool {
    tab.is_some()
}

impl Render for BrowserView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = self.overlay;
        let page_area = div()
            .id("browser-page-area")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .child(self.page_surface(window, cx))
            .when_some(overlay, |d, kind| d.child(self.overlay_panel(kind, cx)));

        div()
            .id("browser-view")
            .debug_selector(|| "browser-view".into())
            .role(Role::Region)
            .aria_label("Integrated browser")
            .key_context("Browser")
            .track_focus(&self.root_focus)
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(pane_fill())
            .text_color(content(0.96))
            .on_action(
                cx.listener(|this, _: &FocusAddress, window, cx| this.focus_address(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NewTab, _, cx| this.new_tab(cx)))
            .on_action(cx.listener(|this, _: &CloseTab, _, cx| {
                if let Some(tab) = this.active_tab_id() {
                    this.close_tab(tab, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ReopenTab, _, cx| this.reopen_tab(cx)))
            .on_action(cx.listener(|this, _: &ReloadPage, _, cx| this.reload_page(cx)))
            .on_action(cx.listener(|this, _: &BackPage, _, cx| this.go_back(cx)))
            .on_action(cx.listener(|this, _: &ForwardPage, _, cx| this.go_forward(cx)))
            .on_action(cx.listener(|this, _: &ZoomInPage, _, cx| this.step_zoom(0.1, false, cx)))
            .on_action(cx.listener(|this, _: &ZoomOutPage, _, cx| this.step_zoom(-0.1, false, cx)))
            .on_action(cx.listener(|this, _: &ResetZoomPage, _, cx| this.step_zoom(0., true, cx)))
            .on_action(cx.listener(|this, _: &ToggleBookmarkPage, _, cx| this.toggle_bookmark(cx)))
            .on_action(cx.listener(|this, _: &OpenFind, window, cx| this.toggle_find(window, cx)))
            .on_action(
                cx.listener(|this, _: &AnnotatePage, window, cx| this.start_annotation(window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleInspectPage, window, cx| {
                this.toggle_inspect(window, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleDownloadsPage, _, cx| {
                this.toggle_overlay(OverlayKind::Downloads, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleHistoryPage, _, cx| {
                this.toggle_overlay(OverlayKind::History, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleBookmarksPage, _, cx| {
                this.toggle_overlay(OverlayKind::Bookmarks, cx)
            }))
            .on_action(
                cx.listener(|this, _: &NextTabPage, window, cx| this.cycle_tab(1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PrevTabPage, window, cx| this.cycle_tab(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &BrowserTab, _, cx| {
                if this.annotation.is_none()
                    && !this.inspect_mode
                    && let Some(tab) = this.active_tab_id()
                {
                    this.service.key(tab, "Tab", vec![]);
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &BrowserBackTab, _, cx| {
                if this.annotation.is_none()
                    && !this.inspect_mode
                    && let Some(tab) = this.active_tab_id()
                {
                    this.service.key(tab, "Tab", vec!["shift".into()]);
                }
                cx.stop_propagation();
            }))
            .on_action(cx.listener(|this, _: &BrowserEscape, window, cx| {
                if this.annotation.is_some() {
                    this.cancel_annotation(window, cx);
                } else if this.inspect_mode {
                    this.inspect_mode = false;
                    window.focus(&this.page_focus, cx);
                    cx.notify();
                } else if this.overlay.is_some() {
                    this.overlay = None;
                    cx.notify();
                } else if this.find_open {
                    this.close_find(window, cx);
                } else if this.ui.dialog.is_none()
                    && let Some(tab) = this.active_tab_id()
                {
                    this.service.key(tab, "Escape", vec![]);
                }
                cx.stop_propagation();
            }))
            .child(self.tab_strip(cx))
            .child(self.navigation_bar(cx))
            .when(self.find_open, |d| d.child(self.find_bar(cx)))
            .when(self.ui.dialog.is_some(), |d| d.child(self.dialog_bar(cx)))
            .when(self.ui.error.is_some() || self.error.is_some(), |d| {
                d.child(self.error_bar(cx))
            })
            .child(page_area)
            .child(self.status_bar(cx))
    }
}

impl BrowserView {
    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = &self.ui.tabs;
        if tabs.len() < 2 {
            return;
        }
        let current = tabs
            .iter()
            .position(|tab| tab.active || self.ui.active.as_deref() == Some(tab.id.as_str()))
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(tabs.len() as isize) as usize;
        let id = tabs[next].id.clone();
        self.select_tab(id, window, cx);
    }
}

fn annotation_prompt(result: &AnnotationResult) -> String {
    let mut out = format!(
        "Web annotation — {} ({})\n",
        if result.title.trim().is_empty() {
            "Untitled page"
        } else {
            result.title.trim()
        },
        result.url
    );
    if let Some(target) = &result.target {
        let tag = target["tag"].as_str().unwrap_or("element");
        let selector = target["selector"].as_str().unwrap_or("");
        let name = target["name"].as_str().unwrap_or("");
        let text = target["text"].as_str().unwrap_or("");
        let mut target_line = format!("Element: <{tag}>");
        if !name.is_empty() {
            target_line.push_str(&format!(" \"{}\"", truncate(name, 80)));
        }
        if !selector.is_empty() {
            target_line.push_str(&format!(" · selector: {selector}"));
        }
        out.push_str(&target_line);
        out.push('\n');
        if !text.is_empty() {
            out.push_str(&format!("Text: {}\n", truncate(text, 180)));
        }
    }
    out.push_str(&format!("Region: {}x{} px\n", result.width, result.height));
    if !result.note.trim().is_empty() {
        out.push_str(&format!("Note: {}\n", result.note.trim()));
    }
    out.push_str(
        "The cropped screenshot is attached. Use it as visual context for the user's request.",
    );
    out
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

fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub(crate) fn tab_title(tab: &TabInfo) -> String {
    let title = tab.title.trim();
    if !title.is_empty() {
        return truncate(title, 44);
    }
    if tab.url.is_empty() || tab.url == "about:blank" {
        return "New tab".into();
    }
    let without_scheme = tab
        .url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&tab.url);
    let host = without_scheme.split('/').next().unwrap_or(without_scheme);
    truncate(if host.is_empty() { &tab.url } else { host }, 44)
}

fn chrome_button(
    id: &'static str,
    label: &'static str,
    path: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    let ink = content(if enabled { 0.66 } else { 0.26 });
    div()
        .id(id)
        .debug_selector(move || id.into())
        .role(Role::Button)
        .aria_label(label)
        .size(px(24.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_size(px(11.))
        .text_color(ink)
        .when(enabled, |d| {
            d.cursor_pointer()
                .hover(|s| s.bg(content(0.1)).text_color(content(1.)))
        })
        .child(icon(path, 14.).text_color(ink))
}

fn pill_button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .cursor_pointer()
        .h(px(22.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded_md()
        .bg(content(0.07))
        .border_1()
        .border_color(content(0.08))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(content(0.85))
        .hover(|s| s.bg(content(0.13)).text_color(content(1.)))
        .child(label.into())
}

fn overlay_row(
    id: impl Into<gpui::ElementId>,
    title: String,
    subtitle: String,
    icon_path: Option<&'static str>,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .cursor_pointer()
        .mx(px(4.))
        .px(px(6.))
        .py(px(5.))
        .rounded_md()
        .flex()
        .items_center()
        .gap(px(7.))
        .hover(|s| s.bg(content(0.09)))
        .when_some(icon_path, |d, path| {
            d.child(icon(path, 12.).text_color(content(0.45)))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(content(0.9))
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(10.))
                        .text_color(content(0.45))
                        .child(subtitle),
                ),
        )
}

fn empty_overlay(message: String) -> AnyElement {
    div()
        .flex_1()
        .min_h(px(76.))
        .flex()
        .items_center()
        .justify_center()
        .px(px(16.))
        .py(px(18.))
        .text_size(px(11.))
        .text_color(content(0.5))
        .child(message)
        .into_any_element()
}

/// GPUI reports positive wheel deltas for movement toward the start of the
/// content (wheel up / left), while CDP's `mouseWheel` uses the browser
/// convention where positive deltas scroll down / right. Convert and flip.
fn wheel_cdp_delta(delta: gpui::ScrollDelta, shift: bool) -> (f32, f32) {
    let delta = delta.pixel_delta(px(40.));
    let (mut dx, mut dy) = (delta.x.as_f32(), delta.y.as_f32());
    if shift && dx.abs() < 0.5 && dy.abs() >= 0.5 {
        dx = dy;
        dy = 0.;
    }
    (-dx, -dy)
}

fn modifier_bits(modifiers: &gpui::Modifiers) -> u8 {
    let mut bits = 0u8;
    if modifiers.alt {
        bits |= 1;
    }
    if modifiers.control {
        bits |= 2;
    }
    if modifiers.platform {
        bits |= 4;
    }
    if modifiers.shift {
        bits |= 8;
    }
    bits
}

fn keystroke_modifiers(modifiers: &gpui::Modifiers) -> Vec<String> {
    let mut out = Vec::new();
    if modifiers.control {
        out.push("ctrl".into());
    }
    if modifiers.alt {
        out.push("alt".into());
    }
    if modifiers.shift {
        out.push("shift".into());
    }
    if modifiers.platform {
        out.push("meta".into());
    }
    out
}

fn is_bound_browser_shortcut(keystroke: &gpui::Keystroke) -> bool {
    let key = keystroke.key.to_ascii_lowercase();
    let m = &keystroke.modifiers;
    let primary = m.control || m.platform;
    if primary && !m.alt {
        match key.as_str() {
            "l" | "t" | "w" | "r" | "d" | "f" | "=" | "+" | "-" | "0" => return true,
            "a" | "i" | "h" | "o" if m.shift => return true,
            _ => {}
        }
    }
    if key == "f5" || key == "f12" || (key == "tab" && m.control) || key == "escape" || key == "tab"
    {
        return true;
    }
    if key == "left" || key == "right" {
        if m.alt {
            return true;
        }
        if cfg!(target_os = "macos") && (m.platform || m.control) {
            return true;
        }
    }
    false
}

fn tint(color: u32, alpha: f32) -> gpui::Hsla {
    let mut value: gpui::Hsla = gpui::rgb(color).into();
    value.a = alpha;
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{ScrollDelta, point};

    #[test]
    fn wheel_deltas_flip_gpui_direction_into_cdp_direction() {
        // GPUI positive = wheel up; CDP positive deltaY scrolls down.
        assert_eq!(
            wheel_cdp_delta(ScrollDelta::Lines(point(0., 1.)), false),
            (0., -40.)
        );
        assert_eq!(
            wheel_cdp_delta(ScrollDelta::Lines(point(0., -3.)), false),
            (0., 120.)
        );
        assert_eq!(
            wheel_cdp_delta(ScrollDelta::Pixels(point(px(6.), px(-18.))), false),
            (-6., 18.)
        );
        // Shift + vertical wheel scrolls horizontally in the same direction.
        assert_eq!(
            wheel_cdp_delta(ScrollDelta::Lines(point(0., 2.)), true),
            (-80., 0.)
        );
    }

    #[test]
    fn tab_titles_fall_back_to_the_host_and_annotation_prompt_carries_context() {
        let tab = TabInfo {
            id: "t".into(),
            title: "  Native Browser Demo  ".into(),
            url: "http://127.0.0.1:8765/index.html".into(),
            loading: false,
            can_go_back: false,
            can_go_forward: false,
            zoom: 1.0,
            active: true,
        };
        assert_eq!(tab_title(&tab), "Native Browser Demo");
        let untitled = TabInfo {
            title: String::new(),
            ..tab
        };
        assert_eq!(tab_title(&untitled), "127.0.0.1:8765");
        let annotation = AnnotationResult {
            path: "C:/tmp/a.png".into(),
            url: "https://example.com".into(),
            title: "Example".into(),
            width: 320,
            height: 120,
            note: "Check the header".into(),
            target: Some(serde_json::json!({
                "tag": "h1",
                "name": "Welcome",
                "selector": "main > h1",
                "text": "Welcome to Example"
            })),
        };
        let prompt = annotation_prompt(&annotation);
        assert!(prompt.contains("Web annotation — Example (https://example.com)"));
        assert!(prompt.contains("Element: <h1> \"Welcome\" · selector: main > h1"));
        assert!(prompt.contains("Note: Check the header"));
        assert!(prompt.contains("cropped screenshot is attached"));
        assert_eq!(human_bytes(47), "47 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
    }
}
