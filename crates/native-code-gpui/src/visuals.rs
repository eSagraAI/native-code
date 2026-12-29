//! Session visuals are a bounded native component tree, with no browser surface.
use crate::theme::{accent_color, content};
use base64::Engine;
use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, Div, EventEmitter, FontWeight, Hsla, ImageFormat,
    IntoElement, MouseButton, PathBuilder, Pixels, Point, Render, Role, SharedString, Stateful,
    Window, canvas, div, fill, point, prelude::*, px, relative, size,
};
use native_code_core::visual::{
    Camera, DiffKind, FlowEdge, FlowNode, MockupKind, Node, SceneObject, Shape, TextSize,
    ThemeColor, TimelineEvent, VisualDocument, VisualRuntime,
};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

mod charts;
pub(crate) mod dither;
mod scene;
#[cfg(test)]
mod tests;

/// The transcript must remeasure this row when its content changes.
pub(crate) struct VisualChanged;
/// A confirmed `visual.send` action: the text the user chose to send to the
/// conversation as a follow-up message.
pub(crate) struct VisualSend(pub String);
pub(crate) struct VisualView {
    document: VisualDocument,
    runtime: Option<VisualRuntime>,
    tree: Option<Node>,
    error: Option<String>,
    width: Rc<Cell<f32>>,
    tracks: HashMap<String, Rc<Cell<Option<Bounds<Pixels>>>>>,
    slider_drag: Option<SliderDrag>,
    orbits: HashMap<String, scene::Orbit>,
    scene_drag: Option<(String, Point<Pixels>)>,
    inputs: HashMap<String, InputSlot>,
    active: HashSet<String>,
    revision: u64,
    scene_cache: HashMap<String, Rc<RefCell<Option<SceneCache>>>>,
    /// Placed in an answer's prose: no title bar, its caption underneath.
    inline: Option<String>,
    /// When the visual first appeared, for its charts' entrances.
    motion: dither::Motion,
    /// Disclosure open state the user chose, by node key.
    disclosures: HashMap<String, bool>,
    /// Host-side table sorting and filtering, by node key.
    tables: HashMap<String, TableState>,
    /// Filter fields of filterable tables, by node key.
    filters: HashMap<String, FilterSlot>,
    /// A send action waiting for the user's confirmation.
    pending_send: Option<PendingSend>,
    /// Successfully dispatched control events, as (tree path, value), for the
    /// host to persist and replay after a reload.
    events: Vec<(String, Value)>,
    /// Events to replay on the first render, loaded by the host.
    replay: Vec<(String, Value)>,
    /// Decoded data-URI images, by node key.
    images: HashMap<String, Option<Arc<gpui::Image>>>,
}
impl EventEmitter<VisualChanged> for VisualView {}
impl EventEmitter<VisualSend> for VisualView {}

#[derive(Default, Clone)]
struct TableState {
    /// Column index and ascending flag.
    sort: Option<(usize, bool)>,
    filter: String,
}
struct PendingSend {
    text: String,
}
struct FilterSlot {
    input: gpui::Entity<crate::input::Input>,
    _subscription: gpui::Subscription,
}
struct SliderDrag {
    key: String,
    handler: String,
    min: f64,
    max: f64,
    step: f64,
}
struct InputSlot {
    input: gpui::Entity<crate::input::Input>,
    handler: String,
    source_value: String,
    _subscription: gpui::Subscription,
}
struct SceneCache {
    revision: u64,
    dimensions: [f32; 2],
    orbit: scene::Orbit,
    projection: Rc<scene::Projection>,
}

fn color(token: &ThemeColor) -> Hsla {
    // Semantic hues need darker variants when the interface uses dark ink.
    let light_surface = content(1.).l < 0.5;
    let hue = |dark, light| gpui::rgb(if light_surface { light } else { dark }).into();
    // Series 1 is the user's accent. A later series of the same hue would be
    // indistinguishable, so it takes the first spare hue that differs.
    let series = |dark, light| {
        let accent = accent_color();
        let near = |c: Hsla| {
            let d = (c.h - accent.h).abs();
            accent.s > 0.25 && d.min(1. - d) < 30. / 360.
        };
        let own: Hsla = hue(dark, light);
        if !near(own) {
            return own;
        }
        [
            (0x2dd4bf, 0x0d7f73),
            (0xe2c541, 0x8a6d00),
            (0xfc5855, 0xd01d21),
        ]
        .into_iter()
        .map(|(dark, light)| hue(dark, light))
        .find(|c| !near(*c))
        .unwrap_or(own)
    };
    match token {
        ThemeColor::Ink => content(1.),
        ThemeColor::Muted => content(0.6),
        ThemeColor::Faint => content(0.2),
        ThemeColor::Accent | ThemeColor::Series1 => accent_color(),
        // Series hues, tuned separately for dark and light surfaces.
        // Semantic colours keep their meaning even when close to the accent.
        ThemeColor::Positive => hue(0x4fd57f, 0x0a924b),
        ThemeColor::Negative => hue(0xfc5855, 0xd01d21),
        ThemeColor::Warning => hue(0xfea247, 0xd96700),
        ThemeColor::Series2 => series(0x4fd57f, 0x0a924b),
        ThemeColor::Series3 => series(0xb77df8, 0x863ad2),
        ThemeColor::Series4 => series(0xfea247, 0xd96700),
        ThemeColor::Series5 => series(0xfa78b2, 0xd12c80),
        ThemeColor::Series6 => series(0x3faff3, 0x0077d7),
    }
}
fn control(id: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id.into())
        .role(Role::Button)
        .focusable()
        .tab_stop(true)
        .h(px(26.))
        .px(px(9.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_size(px(12.))
        .line_height(px(16.))
        .cursor_pointer()
}
fn button(id: impl Into<SharedString>) -> Stateful<Div> {
    control(id)
        .border_1()
        .border_color(content(0.12))
        .text_color(content(0.8))
        .hover(|s| s.bg(content(0.06)).text_color(content(1.)))
        .focus(|s| s.border_color(accent_color()))
}
fn tab_button(id: impl Into<SharedString>, selected: bool) -> Stateful<Div> {
    let light = content(1.).l < 0.5;
    let selected_fill: Hsla = gpui::rgb(if light { 0x000000 } else { 0xffffff }).into();
    let selected_text: Hsla = gpui::rgb(if light { 0xffffff } else { 0x141414 }).into();
    control(id)
        .text_color(if selected {
            selected_text
        } else {
            content(0.6)
        })
        .when(selected, |d| d.bg(selected_fill))
        .hover(move |s| {
            if selected {
                s.bg(selected_fill).text_color(selected_text)
            } else {
                s.bg(content(0.06)).text_color(content(1.))
            }
        })
        .focus_visible(move |s| {
            s.bg(if selected {
                selected_fill
            } else {
                content(0.08)
            })
        })
}

fn activated(event: &gpui::KeyDownEvent) -> bool {
    matches!(event.keystroke.key.as_str(), "enter" | "space" | " ")
}

impl VisualView {
    pub(crate) fn new(document: VisualDocument, cx: &mut Context<Self>) -> Self {
        Self::with_replay(document, Vec::new(), cx)
    }
    pub(crate) fn with_replay(
        document: VisualDocument,
        replay: Vec<(String, Value)>,
        _cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            document,
            runtime: None,
            tree: None,
            error: None,
            width: Rc::new(Cell::new(640.)),
            tracks: HashMap::new(),
            slider_drag: None,
            orbits: HashMap::new(),
            scene_drag: None,
            inputs: HashMap::new(),
            active: HashSet::new(),
            revision: 0,
            scene_cache: HashMap::new(),
            inline: None,
            motion: dither::Motion(std::time::Instant::now()),
            disclosures: HashMap::new(),
            tables: HashMap::new(),
            filters: HashMap::new(),
            pending_send: None,
            events: Vec::new(),
            replay,
            images: HashMap::new(),
        };
        this.initialize();
        this
    }
    /// The dispatched control events the host persists for this visual.
    pub(crate) fn events(&self) -> &[(String, Value)] {
        &self.events
    }
    /// Draws the visual inside an answer, captioned, or back in its own row.
    pub(crate) fn set_inline(&mut self, caption: Option<String>, cx: &mut Context<Self>) {
        if self.inline != caption {
            self.inline = caption;
            self.changed(cx);
        }
    }
    fn initialize(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.error = None;
        self.tree = None;
        self.runtime = None;
        self.pending_send = None;
        self.events.clear();
        let replay = std::mem::take(&mut self.replay);
        match self
            .document
            .validate()
            .and_then(|()| VisualRuntime::new(&self.document.source))
            .and_then(|mut runtime| {
                // Replay recovers the state the user chose before a reload;
                // only the events the current program still accepts stay in
                // the log, so a later change never extends a stale prefix.
                if replay.is_empty() {
                    let tree = runtime.render()?;
                    Ok((runtime, tree, 0))
                } else {
                    let (tree, applied) = runtime.replay(&replay)?;
                    Ok((runtime, tree, applied))
                }
            }) {
            Ok((runtime, tree, applied)) => {
                self.runtime = Some(runtime);
                self.tree = Some(tree);
                self.events = replay.into_iter().take(applied).collect();
            }
            Err(error) => self.error = Some(error),
        }
    }
    fn changed(&self, cx: &mut Context<Self>) {
        cx.emit(VisualChanged);
        cx.notify();
    }
    fn dispatch(&mut self, key: &str, handler: &str, value: Value, cx: &mut Context<Self>) {
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        match runtime.dispatch(handler, value.clone()) {
            Ok(tree) => {
                self.revision = self.revision.wrapping_add(1);
                // Record the event by tree path so a reload can replay it;
                // continuous controls coalesce into their latest value.
                let coalesce = matches!(
                    node_at(&tree, key),
                    Some(Node::Slider { .. } | Node::Input { .. })
                );
                if coalesce && self.events.last().is_some_and(|(path, _)| path == key) {
                    if let Some(last) = self.events.last_mut() {
                        last.1 = value;
                    }
                } else {
                    self.events.push((key.to_owned(), value));
                    if self.events.len() > 64 {
                        self.events.remove(0);
                    }
                }
                // A render refreshes callback capabilities. A pointer drag and a
                // focused input survive that render, so refresh their bindings too.
                if let Some(drag) = self.slider_drag.as_mut() {
                    if let Some(Node::Slider {
                        handler,
                        min,
                        max,
                        step,
                        ..
                    }) = node_at(&tree, &drag.key)
                    {
                        drag.handler = handler.clone();
                        drag.min = *min;
                        drag.max = *max;
                        drag.step = *step;
                    } else {
                        self.slider_drag = None;
                    }
                }
                for (key, slot) in &mut self.inputs {
                    if let Some(Node::Input { handler, .. }) = node_at(&tree, key) {
                        slot.handler = handler.clone();
                    }
                }
                self.tree = Some(tree);
                self.error = None;
            }
            Err(error) => {
                self.error = Some(error);
                self.slider_drag = None;
                self.scene_drag = None;
            }
        }
        self.changed(cx);
    }
    fn slide(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some(drag) = &self.slider_drag else {
            return;
        };
        let Some(bounds) = self.tracks.get(&drag.key).and_then(|b| b.get()) else {
            return;
        };
        let fraction = ((x - bounds.left()).as_f32() / bounds.size.width.as_f32().max(1.))
            .clamp(0., 1.) as f64;
        let raw = drag.min + (drag.max - drag.min) * fraction;
        let value = (drag.min + ((raw - drag.min) / drag.step).round() * drag.step)
            .clamp(drag.min, drag.max);
        let handler = drag.handler.clone();
        let key = drag.key.clone();
        self.dispatch(&key, &handler, json!(value), cx);
    }
    fn node(&mut self, node: &Node, key: String, cx: &mut Context<Self>) -> AnyElement {
        self.active.insert(key.clone());
        match node {
            Node::Column { children, gap }
            | Node::Row { children, gap }
            | Node::Grid { children, gap, .. }
            | Node::Card { children, gap } => {
                let mut layout = div().w_full().min_w_0().gap(px(*gap));
                if matches!(node, Node::Card { .. }) {
                    layout = layout
                        .p_4()
                        .rounded_xl()
                        .bg(content(0.03))
                        .border_1()
                        .border_color(content(0.08));
                }
                let mut cells = Vec::with_capacity(children.len());
                for (i, child) in children.iter().enumerate() {
                    let element = self.node(child, format!("{key}/{i}"), cx);
                    cells.push(
                        div()
                            .min_w_0()
                            .when(matches!(node, Node::Row { .. }), |d| {
                                d.flex_1().min_w(px(120.))
                            })
                            .child(element)
                            .into_any_element(),
                    );
                }
                if let Node::Grid { columns, .. } = node {
                    let responsive =
                        ((*columns).min((self.width.get() / 180.).floor().max(1.) as usize)).max(1);
                    layout = layout
                        .flex()
                        .flex_col()
                        .children(crate::primitives::grid_rows(cells, responsive, px(*gap)));
                } else if matches!(node, Node::Row { .. }) {
                    layout = layout.flex().flex_wrap().items_start().children(cells);
                } else {
                    layout = layout.flex().flex_col().children(cells);
                }
                layout.into_any_element()
            }
            Node::Text {
                text,
                size,
                color: token,
            } => {
                let font_size = match size {
                    TextSize::Caption => 11.,
                    TextSize::Small => 12.,
                    TextSize::Body => 14.,
                    TextSize::Subtitle => 17.,
                    TextSize::Title => 22.,
                    TextSize::Hero => 34.,
                };
                div()
                    .min_w_0()
                    .text_size(px(font_size))
                    .line_height(px(font_size * 1.45))
                    .text_color(color(token))
                    .when(
                        matches!(size, TextSize::Subtitle | TextSize::Title | TextSize::Hero),
                        |d| d.font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(text.clone())
                    .into_any_element()
            }
            Node::Stat {
                label,
                value,
                detail,
                color: token,
                delta,
                trend,
                lower_is_better,
            } => {
                let (delta, detail) = match (delta, detail) {
                    (Some(delta), detail) => (Some(delta.clone()), detail.clone()),
                    (None, Some(detail)) => match charts::split_delta(detail) {
                        Some((delta, rest)) => (
                            Some(delta.to_owned()),
                            (!rest.is_empty()).then(|| rest.to_owned()),
                        ),
                        None => (None, Some(detail.clone())),
                    },
                    (None, None) => (None, None),
                };
                let tint = if matches!(
                    token,
                    ThemeColor::Ink | ThemeColor::Muted | ThemeColor::Faint
                ) {
                    accent_color()
                } else {
                    color(token)
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(content(0.6))
                            .truncate()
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(30.))
                            .line_height(px(38.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_features(crate::right_panel::tabular())
                            .text_color(color(token))
                            .child(value.clone()),
                    )
                    .when(delta.is_some() || detail.is_some(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_x_2()
                                .children(
                                    delta.as_deref().map(|d| charts::delta(d, *lower_is_better)),
                                )
                                .children(detail.map(|detail| {
                                    div()
                                        .text_size(px(12.))
                                        .text_color(content(0.55))
                                        .child(detail)
                                })),
                        )
                    })
                    .when(trend.len() > 1, |d| {
                        d.child(
                            div()
                                .pt_2()
                                .child(charts::trend(trend.clone(), tint, self.motion)),
                        )
                    })
                    .into_any_element()
            }
            Node::Table {
                columns,
                rows,
                sortable,
                filterable,
            } => {
                // Sorting and filtering are host-side view state: they never
                // round-trip through the sandbox.
                let state = self.tables.entry(key.clone()).or_default().clone();
                let mut visible: Vec<&Vec<String>> = rows.iter().collect();
                if !state.filter.is_empty() {
                    let needle = state.filter.to_lowercase();
                    visible
                        .retain(|row| row.iter().any(|cell| cell.to_lowercase().contains(&needle)));
                }
                if let Some((column, ascending)) = state.sort
                    && column < columns.len()
                {
                    visible.sort_by(|a, b| {
                        let ordering = compare_cells(&a[column], &b[column]);
                        if ascending {
                            ordering
                        } else {
                            ordering.reverse()
                        }
                    });
                }
                let mut table = div()
                    .id(SharedString::from(format!("visual-table-{key}")))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .text_size(px(12.));
                if *filterable {
                    if !self.filters.contains_key(&key) {
                        let input = cx.new(|cx| {
                            let mut input = crate::input::Input::field(
                                "Filter rows".to_string(),
                                "Filter rows…".to_string(),
                                content(0.4),
                                cx,
                            );
                            input.set_max_chars(256);
                            input.set_text(state.filter.clone(), cx);
                            input
                        });
                        let filter_key = key.clone();
                        let subscription = cx.subscribe(
                            &input,
                            move |this, input, _: &crate::input::Changed, cx| {
                                let text = input.read(cx).content.to_string();
                                let entry = this.tables.entry(filter_key.clone()).or_default();
                                if entry.filter != text {
                                    entry.filter = text;
                                    cx.notify();
                                }
                            },
                        );
                        self.filters.insert(
                            key.clone(),
                            FilterSlot {
                                input,
                                _subscription: subscription,
                            },
                        );
                    }
                    let slot = self.filters.get(&key).unwrap();
                    if slot.input.read(cx).content.as_ref() != state.filter {
                        slot.input
                            .update(cx, |input, cx| input.set_text(state.filter.clone(), cx));
                    }
                    table = table.child(
                        div()
                            .pb_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(content(0.14))
                            .child(slot.input.clone()),
                    );
                }
                let mut grid = div()
                    .id(SharedString::from(format!("visual-table-grid-{key}")))
                    .w_full()
                    .overflow_x_scroll()
                    .flex()
                    .flex_col()
                    .text_size(px(12.));
                let count = columns.len().max(1);
                let width = (self.width.get() / count as f32).max(100.);
                let header = div()
                    .flex()
                    .min_w(px(width * count as f32))
                    .border_b_1()
                    .border_color(content(0.08))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(content(0.65));
                let mut header = header;
                for (i, column) in columns.iter().enumerate() {
                    let marker = match state.sort {
                        Some((sorted, _)) if sorted == i => {
                            if state.sort.is_some_and(|(_, asc)| asc) {
                                " ▲"
                            } else {
                                " ▼"
                            }
                        }
                        _ => "",
                    };
                    let cell = div()
                        .w(px(width))
                        .flex_shrink_0()
                        .px_2()
                        .py_2()
                        .child(format!("{column}{marker}"));
                    header = if *sortable {
                        let sort_key = key.clone();
                        let sort_key_down = sort_key.clone();
                        header.child(
                            div()
                                .id(SharedString::from(format!("visual-sort-{key}-{i}")))
                                .debug_selector({
                                    let key = key.clone();
                                    move || format!("visual-sort-{key}-{i}")
                                })
                                .role(Role::Button)
                                .aria_label(format!("Sort by {column}"))
                                .focusable()
                                .tab_stop(true)
                                .cursor_pointer()
                                .child(cell)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let entry = this.tables.entry(sort_key.clone()).or_default();
                                    entry.sort = match entry.sort {
                                        Some((column, true)) if column == i => {
                                            Some((column, false))
                                        }
                                        Some((column, false)) if column == i => None,
                                        _ => Some((i, true)),
                                    };
                                    cx.notify();
                                }))
                                .on_key_down(cx.listener(move |this, event, _, cx| {
                                    if activated(event) {
                                        let entry =
                                            this.tables.entry(sort_key_down.clone()).or_default();
                                        entry.sort = match entry.sort {
                                            Some((column, true)) if column == i => {
                                                Some((column, false))
                                            }
                                            Some((column, false)) if column == i => None,
                                            _ => Some((i, true)),
                                        };
                                        cx.notify();
                                        cx.stop_propagation();
                                    }
                                })),
                        )
                    } else {
                        header.child(cell)
                    };
                }
                grid = grid.child(header);
                let row = |cells: &[String]| {
                    div()
                        .flex()
                        .min_w(px(width * count as f32))
                        .border_b_1()
                        .border_color(content(0.08))
                        .children(cells.iter().map(|cell| {
                            div()
                                .w(px(width))
                                .flex_shrink_0()
                                .px_2()
                                .py_2()
                                .child(cell.clone())
                        }))
                };
                for cells in visible {
                    grid = grid.child(row(cells));
                }
                table = table.child(grid);
                table.into_any_element()
            }
            Node::Button {
                label,
                handler,
                disabled,
            } => {
                let handler = handler.clone();
                let keyboard = handler.clone();
                let event_key = key.clone();
                let keyboard_key = key.clone();
                button(SharedString::from(format!("visual-button-{key}")))
                    .debug_selector(move || format!("visual-button-{key}"))
                    .aria_label(label.clone())
                    .child(label.clone())
                    .when(*disabled, |d| d.opacity(0.4).cursor_default())
                    .when(!disabled, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(&event_key, &handler, Value::Null, cx)
                        }))
                        .on_key_down(cx.listener(
                            move |this, event, _, cx| {
                                if activated(event) {
                                    this.dispatch(&keyboard_key, &keyboard, Value::Null, cx);
                                    cx.stop_propagation();
                                }
                            },
                        ))
                    })
                    .into_any_element()
            }
            Node::Toggle {
                label,
                value,
                handler,
            } => {
                let next = !*value;
                let handler = handler.clone();
                let keyboard = handler.clone();
                let event_key = key.clone();
                let keyboard_key = key.clone();
                div()
                    .id(SharedString::from(format!("visual-toggle-{key}")))
                    .debug_selector(move || format!("visual-toggle-{key}"))
                    .role(Role::Switch)
                    .aria_label(label.clone())
                    .aria_toggled(if *value {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .focusable()
                    .tab_stop(true)
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(30.))
                            .h(px(18.))
                            .rounded_full()
                            .bg(if *value {
                                accent_color()
                            } else {
                                content(0.18)
                            })
                            .relative()
                            .child(
                                div()
                                    .absolute()
                                    .top(px(3.))
                                    .left(px(if *value { 15. } else { 3. }))
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(content(1.)),
                            ),
                    )
                    .child(label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch(&event_key, &handler, json!(next), cx)
                    }))
                    .on_key_down(cx.listener(move |this, event, _, cx| {
                        if activated(event) {
                            this.dispatch(&keyboard_key, &keyboard, json!(next), cx);
                            cx.stop_propagation();
                        }
                    }))
                    .into_any_element()
            }
            Node::Slider {
                label,
                value,
                min,
                max,
                step,
                handler,
            } => {
                let fraction =
                    ((*value - *min) / (*max - *min).max(f64::EPSILON)).clamp(0., 1.) as f32;
                let bounds = self
                    .tracks
                    .entry(key.clone())
                    .or_insert_with(|| Rc::new(Cell::new(None)))
                    .clone();
                let min = *min;
                let max = *max;
                let step = *step;
                let current = *value;
                let handler = handler.clone();
                let keyboard = handler.clone();
                let keyboard_key = key.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .min_w(px(120.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap_3()
                            .text_size(px(12.))
                            .child(label.clone())
                            .child(format_number(*value)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("visual-slider-{key}")))
                            .debug_selector({
                                let key = key.clone();
                                move || format!("visual-slider-{key}")
                            })
                            .role(Role::Slider)
                            .aria_label(label.clone())
                            .focusable()
                            .tab_stop(true)
                            .w_full()
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .relative()
                            .cursor_pointer()
                            .child(
                                canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {})
                                    .absolute()
                                    .size_full(),
                            )
                            .child(div().w_full().h(px(4.)).rounded_full().bg(content(0.12)))
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .top(px(8.))
                                    .h(px(4.))
                                    .w(relative(fraction))
                                    .rounded_full()
                                    .bg(accent_color()),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top(px(4.))
                                    .left(relative(fraction))
                                    .ml(px(-6.))
                                    .size(px(12.))
                                    .rounded_full()
                                    .bg(accent_color()),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                                    this.slider_drag = Some(SliderDrag {
                                        key: key.clone(),
                                        handler: handler.clone(),
                                        min,
                                        max,
                                        step,
                                    });
                                    this.slide(event.position.x, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .on_key_down(cx.listener(
                                move |this, event: &gpui::KeyDownEvent, _, cx| {
                                    let next = match event.keystroke.key.as_str() {
                                        "left" | "down" => current - step,
                                        "right" | "up" => current + step,
                                        "home" => min,
                                        "end" => max,
                                        _ => return,
                                    };
                                    this.dispatch(
                                        &keyboard_key,
                                        &keyboard,
                                        json!(next.clamp(min, max)),
                                        cx,
                                    );
                                    cx.stop_propagation();
                                },
                            )),
                    )
                    .into_any_element()
            }
            Node::Tabs {
                labels,
                selected,
                handler,
            } => {
                let mut tabs = div().flex().flex_wrap().gap_1();
                for (i, label) in labels.iter().enumerate() {
                    let handler = handler.clone();
                    let keyboard = handler.clone();
                    let event_key = key.clone();
                    let keyboard_key = key.clone();
                    tabs = tabs.child(
                        tab_button(
                            SharedString::from(format!("visual-tab-{key}-{i}")),
                            i == *selected,
                        )
                        .debug_selector({
                            let key = key.clone();
                            move || format!("visual-tab-{key}-{i}")
                        })
                        .aria_label(label.clone())
                        .aria_toggled(if i == *selected {
                            gpui::Toggled::True
                        } else {
                            gpui::Toggled::False
                        })
                        .child(label.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dispatch(&event_key, &handler, json!(i), cx)
                        }))
                        .on_key_down(cx.listener(
                            move |this, event, _, cx| {
                                if activated(event) {
                                    this.dispatch(&keyboard_key, &keyboard, json!(i), cx);
                                    cx.stop_propagation();
                                }
                            },
                        )),
                    );
                }
                tabs.into_any_element()
            }
            Node::Input {
                label,
                value,
                placeholder,
                handler,
            } => {
                if !self.inputs.contains_key(&key) {
                    let input = cx.new(|cx| {
                        let mut input = crate::input::Input::field(
                            label.clone(),
                            placeholder.clone().unwrap_or_default(),
                            content(0.4),
                            cx,
                        );
                        input.set_max_chars(4096);
                        input.set_text(value.clone(), cx);
                        input
                    });
                    let changed_key = key.clone();
                    let subscription =
                        cx.subscribe(&input, move |this, input, _: &crate::input::Changed, cx| {
                            let value = input.read(cx).content.to_string();
                            let Some(slot) = this.inputs.get_mut(&changed_key) else {
                                return;
                            };
                            if value == slot.source_value {
                                return;
                            }
                            slot.source_value = value.clone();
                            let handler = slot.handler.clone();
                            this.dispatch(&changed_key, &handler, json!(value), cx);
                        });
                    self.inputs.insert(
                        key.clone(),
                        InputSlot {
                            input,
                            handler: handler.clone(),
                            source_value: value.clone(),
                            _subscription: subscription,
                        },
                    );
                }
                let slot = self.inputs.get_mut(&key).unwrap();
                slot.handler = handler.clone();
                slot.source_value = value.clone();
                if slot.input.read(cx).content.as_ref() != value {
                    slot.input
                        .update(cx, |input, cx| input.set_text(value.clone(), cx));
                }
                // The placeholder says what to type; the label stays for
                // assistive technology only.
                div()
                    .id(SharedString::from(format!("visual-input-{key}")))
                    .debug_selector({
                        let key = key.clone();
                        move || format!("visual-input-{key}")
                    })
                    .aria_label(label.clone())
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(content(0.14))
                    .child(slot.input.clone())
                    .into_any_element()
            }
            Node::Select {
                label,
                options,
                selected,
                handler,
            } => {
                // The options name themselves; the label stays for assistive
                // technology only.
                let mut choices = div()
                    .id(SharedString::from(format!("visual-select-{key}")))
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .flex()
                    .flex_wrap()
                    .gap_1();
                for (i, option) in options.iter().enumerate() {
                    let handler = handler.clone();
                    let keyboard = handler.clone();
                    let event_key = key.clone();
                    let keyboard_key = key.clone();
                    choices = choices.child(
                        button(SharedString::from(format!("visual-option-{key}-{i}")))
                            .debug_selector({
                                let key = key.clone();
                                move || format!("visual-option-{key}-{i}")
                            })
                            .aria_label(option.clone())
                            .child(option.clone())
                            .when(i == *selected, |d| {
                                d.bg(content(0.09))
                                    .border_color(accent_color())
                                    .text_color(content(1.))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dispatch(&event_key, &handler, json!(i), cx)
                            }))
                            .on_key_down(cx.listener(move |this, event, _, cx| {
                                if activated(event) {
                                    this.dispatch(&keyboard_key, &keyboard, json!(i), cx);
                                    cx.stop_propagation();
                                }
                            })),
                    );
                }
                choices.into_any_element()
            }
            Node::Chart {
                chart_type,
                series,
                labels,
                height,
            } => charts::chart(
                *chart_type,
                series.clone(),
                labels.clone(),
                *height,
                self.motion,
                format!("visual-chart-{key}").into(),
            ),
            Node::Gauge {
                label,
                value,
                min,
                max,
                unit,
                color: token,
            } => charts::gauge(
                label.clone(),
                *value,
                *min,
                *max,
                unit.clone(),
                *token,
                self.motion,
            ),
            Node::Donut {
                slices,
                label,
                value,
            } => charts::donut(
                slices.clone(),
                label.clone(),
                value.clone(),
                self.motion,
                format!("visual-donut-{key}").into(),
            ),
            Node::Heatmap {
                values,
                rows,
                columns,
                color: token,
            } => charts::heatmap(
                values.clone(),
                rows.clone(),
                columns.clone(),
                *token,
                self.motion,
                format!("visual-heatmap-{key}").into(),
            ),
            Node::Progress {
                label,
                value,
                max,
                detail,
                color: token,
            } => charts::progress(
                label.clone(),
                *value,
                *max,
                detail.clone(),
                *token,
                self.motion,
            ),
            Node::Section {
                title,
                children,
                gap,
            } => {
                let mut column = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(*gap))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(0.65))
                            .child(title.clone()),
                    );
                for (i, child) in children.iter().enumerate() {
                    column = column.child(div().min_w_0().child(self.node(
                        child,
                        format!("{key}/{i}"),
                        cx,
                    )));
                }
                column.into_any_element()
            }
            Node::Collapsible {
                label,
                children,
                open,
                gap,
            } => {
                let effective = self.disclosures.get(&key).copied().unwrap_or(*open);
                let toggle_key = key.clone();
                let toggle_key_down = toggle_key.clone();
                let header = div()
                    .id(SharedString::from(format!("visual-collapsible-{key}")))
                    .debug_selector({
                        let key = key.clone();
                        move || format!("visual-collapsible-{key}")
                    })
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_expanded(effective)
                    .focusable()
                    .tab_stop(true)
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(
                        div()
                            .w(px(12.))
                            .text_color(content(0.5))
                            .child(if effective { "▾" } else { "▸" }),
                    )
                    .child(label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.disclosures.insert(toggle_key.clone(), !effective);
                        this.changed(cx);
                    }))
                    .on_key_down(cx.listener(move |this, event, _, cx| {
                        if activated(event) {
                            this.disclosures.insert(toggle_key_down.clone(), !effective);
                            this.changed(cx);
                            cx.stop_propagation();
                        }
                    }));
                let mut column = div().w_full().min_w_0().flex().flex_col().child(header);
                if effective {
                    let mut body = div().flex().flex_col().gap(px(*gap)).pt_2().min_w_0();
                    for (i, child) in children.iter().enumerate() {
                        body = body.child(div().min_w_0().child(self.node(
                            child,
                            format!("{key}/{i}"),
                            cx,
                        )));
                    }
                    column = column.child(body);
                }
                column.into_any_element()
            }
            Node::Markdown { text } => markdown_text(text),
            Node::Image {
                src,
                alt,
                width,
                height,
            } => {
                if !self.images.contains_key(&key) {
                    let decoded = decode_data_image(src);
                    self.images.insert(key.clone(), decoded);
                }
                let image = self.images.get(&key).cloned().flatten();
                let mut frame = div().min_w_0().overflow_hidden().rounded_lg();
                if let Some(width) = width {
                    frame = frame.w(px(*width));
                }
                if let Some(height) = height {
                    frame = frame.h(px(*height));
                }
                match image {
                    Some(image) => frame
                        .child(
                            gpui::img(gpui::ImageSource::from(image))
                                .size_full()
                                .object_fit(gpui::ObjectFit::Contain),
                        )
                        .into_any_element(),
                    None => frame
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .text_size(px(12.))
                                .text_color(content(0.5))
                                .child(
                                    alt.clone()
                                        .unwrap_or_else(|| "Image could not be decoded".into()),
                                ),
                        )
                        .into_any_element(),
                }
            }
            Node::Timeline { events } => {
                let mut column = div().flex().flex_col().w_full().min_w_0();
                for (i, event) in events.iter().enumerate() {
                    let last = i + 1 == events.len();
                    column = column.child(timeline_event(event, last));
                }
                column.into_any_element()
            }
            Node::Flow {
                nodes,
                edges,
                height,
            } => self.flow(key, *height, nodes.clone(), edges.clone()),
            Node::Checkbox {
                label,
                value,
                handler,
            } => {
                let next = !*value;
                let handler = handler.clone();
                let keyboard = handler.clone();
                let event_key = key.clone();
                let keyboard_key = key.clone();
                div()
                    .id(SharedString::from(format!("visual-checkbox-{key}")))
                    .debug_selector({
                        let key = key.clone();
                        move || format!("visual-checkbox-{key}")
                    })
                    .role(Role::CheckBox)
                    .aria_label(label.clone())
                    .aria_toggled(if *value {
                        gpui::Toggled::True
                    } else {
                        gpui::Toggled::False
                    })
                    .focusable()
                    .tab_stop(true)
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(16.))
                            .flex_shrink_0()
                            .rounded_sm()
                            .border_1()
                            .border_color(if *value {
                                accent_color()
                            } else {
                                content(0.25)
                            })
                            .bg(if *value { accent_color() } else { content(0.) })
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(*value, |d| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .line_height(px(12.))
                                        .text_color(content(1.))
                                        .child("✓"),
                                )
                            }),
                    )
                    .child(label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch(&event_key, &handler, json!(next), cx)
                    }))
                    .on_key_down(cx.listener(move |this, event, _, cx| {
                        if activated(event) {
                            this.dispatch(&keyboard_key, &keyboard, json!(next), cx);
                            cx.stop_propagation();
                        }
                    }))
                    .into_any_element()
            }
            Node::Radio {
                label,
                options,
                selected,
                handler,
            } => {
                let mut group = div()
                    .id(SharedString::from(format!("visual-radio-{key}")))
                    .debug_selector({
                        let key = key.clone();
                        move || format!("visual-radio-{key}")
                    })
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .flex()
                    .flex_col()
                    .gap_1();
                for (i, option) in options.iter().enumerate() {
                    let chosen = i == *selected;
                    let handler = handler.clone();
                    let keyboard = handler.clone();
                    let event_key = key.clone();
                    let keyboard_key = key.clone();
                    group = group.child(
                        div()
                            .id(SharedString::from(format!("visual-radio-{key}-{i}")))
                            .debug_selector({
                                let key = key.clone();
                                move || format!("visual-radio-{key}-{i}")
                            })
                            .role(Role::RadioButton)
                            .aria_label(option.clone())
                            .aria_toggled(if chosen {
                                gpui::Toggled::True
                            } else {
                                gpui::Toggled::False
                            })
                            .focusable()
                            .tab_stop(true)
                            .flex()
                            .items_center()
                            .gap_2()
                            .py_1()
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(16.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(if chosen {
                                        accent_color()
                                    } else {
                                        content(0.25)
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(chosen, |d| {
                                        d.child(
                                            div().size(px(8.)).rounded_full().bg(accent_color()),
                                        )
                                    }),
                            )
                            .child(option.clone())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.dispatch(&event_key, &handler, json!(i), cx)
                            }))
                            .on_key_down(cx.listener(move |this, event, _, cx| {
                                if activated(event) {
                                    this.dispatch(&keyboard_key, &keyboard, json!(i), cx);
                                    cx.stop_propagation();
                                }
                            })),
                    );
                }
                group.into_any_element()
            }
            Node::Mockup {
                variant,
                title,
                children,
                gap,
            } => {
                let mut body = div().flex().flex_col().gap(px(*gap)).p_3().min_w_0();
                for (i, child) in children.iter().enumerate() {
                    body = body.child(div().min_w_0().child(self.node(
                        child,
                        format!("{key}/{i}"),
                        cx,
                    )));
                }
                if matches!(variant, MockupKind::Terminal) {
                    body = div()
                        .font_family(crate::fonts::mono())
                        .text_size(px(12.))
                        .child(body);
                }
                let dots = || {
                    div().flex().gap_1().children(
                        (0..3).map(|_| div().size(px(8.)).rounded_full().bg(content(0.18))),
                    )
                };
                let caption = |text: Option<String>| {
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.55))
                        .min_w_0()
                        .truncate()
                        .children(text)
                };
                match variant {
                    MockupKind::App => div()
                        .w_full()
                        .min_w_0()
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.1))
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .border_b_1()
                                .border_color(content(0.08))
                                .child(dots())
                                .child(caption(title.clone())),
                        )
                        .child(body)
                        .into_any_element(),
                    MockupKind::Browser => div()
                        .w_full()
                        .min_w_0()
                        .rounded_xl()
                        .border_1()
                        .border_color(content(0.1))
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .border_b_1()
                                .border_color(content(0.08))
                                .child(dots())
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .px_3()
                                        .py_1()
                                        .rounded_full()
                                        .bg(content(0.05))
                                        .text_size(px(11.))
                                        .font_family(crate::fonts::mono())
                                        .text_color(content(0.55))
                                        .truncate()
                                        .children(title.clone()),
                                ),
                        )
                        .child(body)
                        .into_any_element(),
                    MockupKind::Mobile => div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .w(px(300.))
                                .max_w_full()
                                .min_w_0()
                                .rounded(px(28.))
                                .border_1()
                                .border_color(content(0.14))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex()
                                        .justify_center()
                                        .py_2()
                                        .border_b_1()
                                        .border_color(content(0.08))
                                        .child(
                                            div()
                                                .w(px(60.))
                                                .h(px(4.))
                                                .rounded_full()
                                                .bg(content(0.18)),
                                        ),
                                )
                                .child(body)
                                .children(title.as_ref().map(|text| {
                                    div()
                                        .px_3()
                                        .py_2()
                                        .text_size(px(11.))
                                        .text_color(content(0.45))
                                        .child(text.clone())
                                })),
                        )
                        .into_any_element(),
                    MockupKind::Terminal => div()
                        .w_full()
                        .min_w_0()
                        .rounded_lg()
                        .border_1()
                        .border_color(content(0.1))
                        .bg(content(0.03))
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .border_b_1()
                                .border_color(content(0.08))
                                .child(dots())
                                .child(caption(Some(
                                    title.clone().unwrap_or_else(|| "Terminal".into()),
                                ))),
                        )
                        .child(body)
                        .into_any_element(),
                }
            }
            Node::Diff { lines } => div()
                .id(SharedString::from(format!("visual-diff-{key}")))
                .w_full()
                .min_w_0()
                .overflow_x_scroll()
                .rounded_lg()
                .border_1()
                .border_color(content(0.08))
                .py_2()
                .flex()
                .flex_col()
                .font_family(crate::fonts::mono())
                .text_size(px(12.))
                .children(lines.iter().map(|line| {
                    let (prefix, tint) = match line.kind {
                        DiffKind::Added => ("+", color(&ThemeColor::Positive)),
                        DiffKind::Removed => ("-", color(&ThemeColor::Negative)),
                        DiffKind::Context => (" ", content(0.55)),
                    };
                    div()
                        .flex()
                        .gap_2()
                        .px_3()
                        .min_w_0()
                        .child(
                            div()
                                .w(px(10.))
                                .flex_shrink_0()
                                .text_color(tint)
                                .child(prefix),
                        )
                        .child(div().min_w_0().text_color(tint).child(line.text.clone()))
                }))
                .into_any_element(),
            Node::Sparkline {
                label,
                values,
                color: token,
            } => div()
                .flex()
                .flex_col()
                .gap_1()
                .w_full()
                .min_w_0()
                .children(label.as_ref().map(|label| {
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.6))
                        .child(label.clone())
                }))
                .child(div().h(px(56.)).w_full().child(charts::trend(
                    values.clone(),
                    color(token),
                    self.motion,
                )))
                .into_any_element(),
            Node::Scatter { series, height } => charts::scatter(
                series.clone(),
                *height,
                self.motion,
                format!("visual-scatter-{key}").into(),
            ),
            Node::Send {
                label,
                text,
                handler,
            } => {
                let handler = handler.clone();
                let keyboard = handler.clone();
                let event_key = key.clone();
                let keyboard_key = key.clone();
                let send_text = text.clone();
                let send_keyboard = text.clone();
                button(SharedString::from(format!("visual-send-{key}")))
                    .debug_selector({
                        let key = key.clone();
                        move || format!("visual-send-{key}")
                    })
                    .aria_label(label.clone())
                    .child(label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.dispatch(&event_key, &handler, Value::Null, cx);
                        this.pending_send = Some(PendingSend {
                            text: send_text.clone(),
                        });
                        this.changed(cx);
                    }))
                    .on_key_down(cx.listener(move |this, event, _, cx| {
                        if activated(event) {
                            this.dispatch(&keyboard_key, &keyboard, Value::Null, cx);
                            this.pending_send = Some(PendingSend {
                                text: send_keyboard.clone(),
                            });
                            this.changed(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .into_any_element()
            }
            Node::Canvas {
                width,
                height,
                shapes,
            } => drawing(*width, *height, shapes.clone()),
            Node::Scene {
                width: _,
                height,
                objects,
                camera,
            } => self.scene(key, *height, objects.clone(), camera.clone(), cx),
        }
    }
    fn scene(
        &mut self,
        key: String,
        height: f32,
        objects: Vec<SceneObject>,
        camera: Camera,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let orbit = *self.orbits.entry(key.clone()).or_default();
        let wheel_key = key.clone();
        let reset_key = key.clone();
        let keyboard_key = key.clone();
        let reset_keyboard = key.clone();
        let cache = self.scene_cache.entry(key.clone()).or_default().clone();
        let revision = self.revision;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .child(
                div()
                    .id(SharedString::from(format!("visual-scene-{key}")))
                    .debug_selector({
                        let key = key.clone();
                        move || format!("visual-scene-{key}")
                    })
                    .w_full()
                    .focusable()
                    .tab_stop(true)
                    .aria_label(
                        "3D scene; arrow keys orbit, plus and minus zoom, zero resets camera",
                    )
                    .h(px(height))
                    .overflow_hidden()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.08))
                    .cursor(gpui::CursorStyle::OpenHand)
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                let dimensions =
                                    [bounds.size.width.as_f32(), bounds.size.height.as_f32()];
                                let mut cached = cache.borrow_mut();
                                if cached.as_ref().is_none_or(|c| {
                                    c.revision != revision
                                        || c.dimensions != dimensions
                                        || c.orbit != orbit
                                }) {
                                    *cached = Some(SceneCache {
                                        revision,
                                        dimensions,
                                        orbit,
                                        projection: Rc::new(scene::project(
                                            &objects,
                                            &camera,
                                            orbit,
                                            dimensions[0],
                                            dimensions[1],
                                        )),
                                    });
                                }
                                let projection = cached.as_ref().unwrap().projection.clone();
                                drop(cached);
                                window.with_content_mask(
                                    Some(gpui::ContentMask { bounds }),
                                    |window| {
                                        for surface in &projection.order {
                                            match surface {
                                                scene::Surface::Face(index) => {
                                                    let face = &projection.faces[*index];
                                                    let mut fill = color(&face.color);
                                                    fill.l *= face.light;
                                                    paint_path(
                                                        &face.points,
                                                        bounds.origin,
                                                        1.,
                                                        0.,
                                                        true,
                                                        fill,
                                                        window,
                                                    );
                                                }
                                                scene::Surface::Stroke(index) => {
                                                    let stroke = &projection.strokes[*index];
                                                    paint_path(
                                                        &stroke.points,
                                                        bounds.origin,
                                                        1.,
                                                        stroke.width,
                                                        false,
                                                        color(&stroke.color),
                                                        window,
                                                    );
                                                }
                                            }
                                        }
                                    },
                                );
                            },
                        )
                        .size_full(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            this.scene_drag = Some((key.clone(), event.position));
                            cx.stop_propagation();
                        }),
                    )
                    .on_scroll_wheel(cx.listener(
                        move |this, event: &gpui::ScrollWheelEvent, _, cx| {
                            // Modifier zoom leaves ordinary transcript scrolling available.
                            if event.modifiers.control || event.modifiers.platform {
                                let orbit = this.orbits.entry(wheel_key.clone()).or_default();
                                orbit.zoom = (orbit.zoom
                                    * (event.delta.pixel_delta(px(16.)).y.as_f32() * 0.008).exp())
                                .clamp(0.15, 8.);
                                cx.notify();
                                cx.stop_propagation();
                            }
                        },
                    ))
                    .on_key_down(cx.listener(move |this, event: &gpui::KeyDownEvent, _, cx| {
                        let orbit = this.orbits.entry(keyboard_key.clone()).or_default();
                        match event.keystroke.key.as_str() {
                            "left" => orbit.yaw -= 0.12,
                            "right" => orbit.yaw += 0.12,
                            "up" => orbit.pitch = (orbit.pitch - 0.12).max(-1.45),
                            "down" => orbit.pitch = (orbit.pitch + 0.12).min(1.45),
                            "+" | "=" => orbit.zoom = (orbit.zoom / 1.2).max(0.15),
                            "-" => orbit.zoom = (orbit.zoom * 1.2).min(8.),
                            "0" => *orbit = scene::Orbit::default(),
                            _ => return,
                        }
                        cx.notify();
                        cx.stop_propagation();
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.))
                    .text_color(content(0.45))
                    .child(
                        div()
                            .flex_1()
                            .child("Drag to orbit · ⌘/Ctrl + scroll to zoom"),
                    )
                    .child(
                        button(SharedString::from(format!(
                            "visual-camera-reset-{reset_key}"
                        )))
                        .aria_label("Reset scene camera")
                        .child("Reset camera")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.orbits.remove(&reset_key);
                            cx.notify();
                        }))
                        .on_key_down(cx.listener(
                            move |this, event, _, cx| {
                                if activated(event) {
                                    this.orbits.remove(&reset_keyboard);
                                    cx.notify();
                                    cx.stop_propagation();
                                }
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    /// A layered flow diagram: nodes sit in columns by dependency depth and
    /// edges are elbows with arrowheads. The host computes the layout.
    fn flow(
        &mut self,
        key: String,
        height: f32,
        nodes: Vec<FlowNode>,
        edges: Vec<FlowEdge>,
    ) -> AnyElement {
        const BOX_W: f32 = 132.;
        const BOX_H: f32 = 40.;
        const GAP_X: f32 = 56.;
        const GAP_Y: f32 = 18.;
        let index: HashMap<String, usize> = nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (node.id.clone(), i))
            .collect();
        // Layer by longest path from a root; cycles stop at the node count.
        let mut layer = vec![0usize; nodes.len()];
        for _ in 0..nodes.len() {
            let mut changed = false;
            for edge in &edges {
                let (Some(&from), Some(&to)) =
                    (index.get(edge.from.as_str()), index.get(edge.to.as_str()))
                else {
                    continue;
                };
                if layer[to] < layer[from] + 1 && layer[from] + 1 < nodes.len() {
                    layer[to] = layer[from] + 1;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut counters: HashMap<usize, usize> = HashMap::new();
        let mut positions: Vec<[f32; 2]> = Vec::with_capacity(nodes.len());
        let mut layers = 1usize;
        for (i, _) in nodes.iter().enumerate() {
            let depth = layer[i];
            layers = layers.max(depth + 1);
            let row = counters.entry(depth).or_default();
            positions.push([
                depth as f32 * (BOX_W + GAP_X),
                *row as f32 * (BOX_H + GAP_Y),
            ]);
            *row += 1;
        }
        let rows = counters.values().copied().max().unwrap_or(0).max(1);
        let total_w = (layers as f32 * (BOX_W + GAP_X) - GAP_X).max(1.);
        let total_h = (rows as f32 * (BOX_H + GAP_Y) - GAP_Y).max(1.);
        div()
            .id(SharedString::from(format!("visual-flow-{key}")))
            .debug_selector(move || format!("visual-flow-{key}"))
            .w_full()
            .h(px(height))
            .overflow_hidden()
            .rounded_lg()
            .border_1()
            .border_color(content(0.08))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        let scale = (bounds.size.width.as_f32() / total_w)
                            .min(bounds.size.height.as_f32() / total_h)
                            .min(1.);
                        let origin = bounds.origin
                            + point(
                                px((bounds.size.width.as_f32() - total_w * scale) / 2.),
                                px((bounds.size.height.as_f32() - total_h * scale) / 2.),
                            );
                        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                            // Edges first, under the boxes.
                            for edge in &edges {
                                let (Some(&from), Some(&to)) =
                                    (index.get(edge.from.as_str()), index.get(edge.to.as_str()))
                                else {
                                    continue;
                                };
                                let a = positions[from];
                                let b = positions[to];
                                let (x1, y1) = (a[0] + BOX_W, a[1] + BOX_H / 2.);
                                let (x2, y2) = (b[0], b[1] + BOX_H / 2.);
                                let mid = (x1 + x2) / 2.;
                                let tint = content(0.35);
                                paint_path(
                                    &[[x1, y1], [mid, y1], [mid, y2], [x2 - 6., y2]],
                                    origin,
                                    scale,
                                    1.2,
                                    false,
                                    tint,
                                    window,
                                );
                                // Arrowhead.
                                paint_path(
                                    &[[x2 - 6., y2 - 3.], [x2, y2], [x2 - 6., y2 + 3.]],
                                    origin,
                                    scale,
                                    1.2,
                                    false,
                                    tint,
                                    window,
                                );
                                if let Some(label) = &edge.label {
                                    let text: String = label.chars().take(18).collect();
                                    paint_label(
                                        text,
                                        origin + point(px(mid * scale), px((y1 - 6.) * scale)),
                                        &ThemeColor::Muted,
                                        10. * scale.max(0.7),
                                        window,
                                        cx,
                                    );
                                }
                            }
                            for (i, node) in nodes.iter().enumerate() {
                                let [x, y] = positions[i];
                                let mut wash = color(&node.color);
                                wash.a = 0.10;
                                let mut border = color(&node.color);
                                border.a = 0.45;
                                let rect = Bounds::new(
                                    origin + point(px(x * scale), px(y * scale)),
                                    size(px(BOX_W * scale), px(BOX_H * scale)),
                                );
                                window.paint_quad(fill(rect, wash));
                                // A one-pixel frame around the fill.
                                for edge in [
                                    Bounds::new(rect.origin, size(rect.size.width, px(1.))),
                                    Bounds::new(
                                        rect.origin + point(px(0.), rect.size.height - px(1.)),
                                        size(rect.size.width, px(1.)),
                                    ),
                                    Bounds::new(rect.origin, size(px(1.), rect.size.height)),
                                    Bounds::new(
                                        rect.origin + point(rect.size.width - px(1.), px(0.)),
                                        size(px(1.), rect.size.height),
                                    ),
                                ] {
                                    window.paint_quad(fill(edge, border));
                                }
                                let text: String = node.label.chars().take(20).collect();
                                paint_label(
                                    text,
                                    origin
                                        + point(
                                            px((x + 8.) * scale),
                                            px((y + BOX_H / 2. + 4.) * scale),
                                        ),
                                    &ThemeColor::Ink,
                                    12. * scale.max(0.7),
                                    window,
                                    cx,
                                );
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

impl Render for VisualView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = self.document.title.clone();
        let tree = self.tree.clone();
        let width = self.width.clone();
        let entity = cx.entity().downgrade();
        self.active.clear();
        let body = if let Some(tree) = tree {
            self.node(&tree, "root".into(), cx)
        } else {
            div().into_any_element()
        };
        self.inputs.retain(|key, _| self.active.contains(key));
        self.tracks.retain(|key, _| self.active.contains(key));
        self.orbits.retain(|key, _| self.active.contains(key));
        self.scene_cache.retain(|key, _| self.active.contains(key));
        self.disclosures.retain(|key, _| self.active.contains(key));
        self.tables.retain(|key, _| self.active.contains(key));
        self.filters.retain(|key, _| self.active.contains(key));
        self.images.retain(|key, _| self.active.contains(key));
        let inline = self.inline.clone();
        // A visual in its own row is titled, with reset and copy actions;
        // placed in prose, it is captioned.
        let header = inline.is_none().then(|| {
            let source = self.document.source.clone();
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    button(SharedString::from("visual-reset"))
                        .debug_selector(|| "visual-reset".into())
                        .aria_label("Reset visual")
                        .child("Reset")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.initialize();
                            this.changed(cx);
                        })),
                )
                .child(
                    button(SharedString::from("visual-copy-spec"))
                        .debug_selector(|| "visual-copy-spec".into())
                        .aria_label("Copy visual spec")
                        .child("Copy spec")
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(source.clone()));
                        })),
                )
        });
        div()
            .id("native-session-visual")
            .debug_selector(|| "native-session-visual".into())
            .relative()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(13.))
            .text_color(content(1.))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let old = (width.get() / 180.).floor();
                        width.set(bounds.size.width.as_f32());
                        if old != (width.get() / 180.).floor() {
                            let _ = entity.update(cx, |this, cx| this.changed(cx));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .w_full()
                .h(px(1.)),
            )
            .children(header)
            .children(self.error.iter().map(|error| {
                div()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(color(&ThemeColor::Negative))
                    .text_size(px(12.))
                    .text_color(color(&ThemeColor::Negative))
                    .child(format!("Visual could not update: {error}"))
            }))
            .child(
                div()
                    .id("visual-content")
                    .debug_selector(|| "visual-content".into())
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .child(body),
            )
            .children(self.pending_send.as_ref().map(|pending| {
                let text = pending.text.clone();
                let confirm = text.clone();
                div()
                    .id("visual-send-confirm")
                    .debug_selector(|| "visual-send-confirm".into())
                    .role(Role::Group)
                    .aria_label("Confirm sending to the chat")
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(accent_color())
                    .text_size(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .text_color(content(0.8))
                            .child(format!("Send to the chat: “{text}”")),
                    )
                    .child(
                        button(SharedString::from("visual-send-confirm-yes"))
                            .debug_selector(|| "visual-send-confirm-yes".into())
                            .aria_label("Send to the chat")
                            .child("Send")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pending_send = None;
                                cx.emit(VisualSend(confirm.clone()));
                                this.changed(cx);
                            })),
                    )
                    .child(
                        button(SharedString::from("visual-send-confirm-no"))
                            .debug_selector(|| "visual-send-confirm-no".into())
                            .aria_label("Cancel sending")
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pending_send = None;
                                this.changed(cx);
                            })),
                    )
            }))
            .children(inline.as_ref().filter(|c| !c.is_empty()).map(|caption| {
                div()
                    .text_size(px(12.))
                    .text_color(content(0.5))
                    .child(caption.clone())
            }))
            .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, cx| {
                if !event.dragging() {
                    this.slider_drag = None;
                    this.scene_drag = None;
                    return;
                }
                if this.slider_drag.is_some() {
                    this.slide(event.position.x, cx);
                    cx.stop_propagation();
                }
                if let Some((key, last)) = &mut this.scene_drag {
                    let delta = event.position - *last;
                    *last = event.position;
                    let orbit = this.orbits.entry(key.clone()).or_default();
                    orbit.yaw += delta.x.as_f32() * 0.01;
                    orbit.pitch = (orbit.pitch + delta.y.as_f32() * 0.01).clamp(-1.45, 1.45);
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.slider_drag = None;
                    this.scene_drag = None;
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.slider_drag = None;
                    this.scene_drag = None;
                }),
            )
    }
}

fn node_at<'a>(mut node: &'a Node, key: &str) -> Option<&'a Node> {
    let mut parts = key.split('/');
    if parts.next() != Some("root") {
        return None;
    }
    for part in parts {
        let index = part.parse::<usize>().ok()?;
        node = match node {
            Node::Column { children, .. }
            | Node::Row { children, .. }
            | Node::Grid { children, .. }
            | Node::Card { children, .. }
            | Node::Section { children, .. }
            | Node::Collapsible { children, .. }
            | Node::Mockup { children, .. } => children.get(index)?,
            _ => return None,
        };
    }
    Some(node)
}

/// Numeric-aware cell ordering for sortable tables.
fn compare_cells(a: &str, b: &str) -> std::cmp::Ordering {
    match (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
        (Ok(a), Ok(b)) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

/// Decodes a bounded `data:image/*;base64` URL; anything else is None.
fn decode_data_image(src: &str) -> Option<Arc<gpui::Image>> {
    let (meta, data) = src.split_once(";base64,")?;
    let format = match meta.strip_prefix("data:image/")? {
        "png" => ImageFormat::Png,
        "jpeg" | "jpg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "gif" => ImageFormat::Gif,
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    if bytes.is_empty() || bytes.len() > 384 * 1024 {
        return None;
    }
    Some(Arc::new(gpui::Image::from_bytes(format, bytes)))
}

/// One timeline row: a dot on a rail, with its title, time and detail.
fn timeline_event(event: &TimelineEvent, last: bool) -> AnyElement {
    div()
        .flex()
        .gap_3()
        .min_w_0()
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .w(px(12.))
                .flex_shrink_0()
                .child(
                    div()
                        .size(px(7.))
                        .rounded_full()
                        .bg(color(&event.color))
                        .mt(px(5.)),
                )
                .when(!last, |d| {
                    d.child(div().w(px(1.)).flex_1().bg(content(0.12)).my(px(2.)))
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .min_w_0()
                .pb_3()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_baseline()
                        .gap_x_2()
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(event.title.clone()),
                        )
                        .children(event.time.as_ref().map(|time| {
                            div()
                                .text_size(px(11.))
                                .font_family(crate::fonts::mono())
                                .text_color(content(0.45))
                                .child(time.clone())
                        })),
                )
                .children(event.detail.as_ref().map(|detail| {
                    div()
                        .text_size(px(12.))
                        .text_color(content(0.6))
                        .child(detail.clone())
                })),
        )
        .into_any_element()
}

/// A bounded Markdown subset: headings, bullets, quotes, fences and
/// `code` / **bold** spans. Links render as their text; no raw HTML.
fn markdown_text(text: &str) -> AnyElement {
    let mut blocks = div().flex().flex_col().gap_2().w_full().min_w_0();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut fence = false;
    let mut code: Vec<&str> = Vec::new();
    let flush = |blocks: &mut Div, paragraph: &mut Vec<&str>| {
        if !paragraph.is_empty() {
            let text = paragraph.join(" ");
            paragraph.clear();
            *blocks =
                std::mem::replace(blocks, div()).child(markdown_line(&text, 14., content(0.85)));
        }
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            let _ = rest;
            if fence {
                let joined = code.join("\n");
                code.clear();
                blocks = blocks.child(
                    div()
                        .w_full()
                        .rounded_md()
                        .bg(content(0.05))
                        .p_2()
                        .font_family(crate::fonts::mono())
                        .text_size(px(12.))
                        .child(joined),
                );
            }
            fence = !fence;
            continue;
        }
        if fence {
            code.push(line);
            continue;
        }
        if trimmed.is_empty() {
            flush(&mut blocks, &mut paragraph);
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix("### ") {
            flush(&mut blocks, &mut paragraph);
            blocks = blocks.child(markdown_line(heading, 15., content(1.)));
        } else if let Some(heading) = trimmed.strip_prefix("## ") {
            flush(&mut blocks, &mut paragraph);
            blocks = blocks.child(markdown_line(heading, 17., content(1.)));
        } else if let Some(heading) = trimmed.strip_prefix("# ") {
            flush(&mut blocks, &mut paragraph);
            blocks = blocks.child(markdown_line(heading, 20., content(1.)));
        } else if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            flush(&mut blocks, &mut paragraph);
            blocks = blocks.child(
                div()
                    .flex()
                    .gap_2()
                    .min_w_0()
                    .child(div().text_color(content(0.4)).child("•"))
                    .child(
                        div()
                            .min_w_0()
                            .child(markdown_line(item, 14., content(0.85))),
                    ),
            );
        } else if let Some(quote) = trimmed.strip_prefix("> ") {
            flush(&mut blocks, &mut paragraph);
            blocks = blocks.child(
                div()
                    .border_l_2()
                    .border_color(content(0.2))
                    .pl_3()
                    .child(markdown_line(quote, 14., content(0.6))),
            );
        } else {
            paragraph.push(trimmed);
        }
    }
    flush(&mut blocks, &mut paragraph);
    if fence && !code.is_empty() {
        blocks = blocks.child(
            div()
                .w_full()
                .rounded_md()
                .bg(content(0.05))
                .p_2()
                .font_family(crate::fonts::mono())
                .text_size(px(12.))
                .child(code.join("\n")),
        );
    }
    blocks.into_any_element()
}

/// One markdown line with `code` and **bold** spans.
fn markdown_line(text: &str, size: f32, tint: Hsla) -> AnyElement {
    let mut row = div()
        .flex()
        .flex_wrap()
        .min_w_0()
        .text_size(px(size))
        .text_color(tint);
    let mut rest = text;
    while !rest.is_empty() {
        let code_at = rest.find('`');
        let bold_at = rest.find("**");
        let (at, marker, style) = match (code_at, bold_at) {
            (Some(c), Some(b)) if c <= b => (c, "`", 0),
            (Some(c), None) => (c, "`", 0),
            (_, Some(b)) => (b, "**", 1),
            (None, None) => {
                row = row.child(rest.to_owned());
                break;
            }
        };
        if at > 0 {
            row = row.child(rest[..at].to_owned());
        }
        let after = &rest[at + marker.len()..];
        let Some(end) = after.find(marker) else {
            row = row.child(rest[at..].to_owned());
            break;
        };
        let span = &after[..end];
        row = row.child(if style == 0 {
            div()
                .font_family(crate::fonts::mono())
                .text_size(px(size - 1.))
                .px_1()
                .rounded_sm()
                .bg(content(0.07))
                .child(span.to_owned())
        } else {
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(span.to_owned())
        });
        rest = &after[end + marker.len()..];
    }
    row.into_any_element()
}

fn format_number(value: f64) -> String {
    if value.abs() >= 1_000_000. {
        format!("{:.1}m", value / 1_000_000.)
    } else if value.abs() >= 10_000. {
        format!("{:.1}k", value / 1_000.)
    } else if value.fract().abs() < 0.00001 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}
fn paint_path(
    points: &[[f32; 2]],
    origin: Point<Pixels>,
    scale: f32,
    width: f32,
    closed: bool,
    color: Hsla,
    window: &mut Window,
) {
    if points.is_empty() {
        return;
    }
    let mut path = if closed {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke(px(width))
    };
    for (i, p) in points.iter().enumerate() {
        let p = origin + point(px(p[0] * scale), px(p[1] * scale));
        if i == 0 {
            path.move_to(p);
        } else {
            path.line_to(p);
        }
    }
    if closed {
        path.close();
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}
fn paint_label(
    text: String,
    at: Point<Pixels>,
    token: &ThemeColor,
    font_size: f32,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let style = window.text_style();
    let run = gpui::TextRun {
        len: text.len(),
        font: style.font(),
        color: color(token),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(text.into(), px(font_size), &[run], None);
    // A label's y is its baseline, as in SVG text and canvas fillText. A line
    // box of ascent + descent has no padding, so its top is one ascent above
    // the baseline.
    let _ = line.paint(
        at - point(px(0.), line.ascent),
        line.ascent + line.descent,
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    );
}
fn drawing(width: f32, height: f32, shapes: Vec<Shape>) -> AnyElement {
    div()
        .w_full()
        .aspect_ratio(width / height)
        .max_h(px(height))
        .overflow_hidden()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    let scale = (bounds.size.width.as_f32() / width)
                        .min(bounds.size.height.as_f32() / height);
                    let origin = bounds.origin
                        + point(
                            px((bounds.size.width.as_f32() - width * scale) / 2.),
                            px(0.),
                        );
                    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                        for shape in &shapes {
                            match shape {
                                Shape::Rect {
                                    x,
                                    y,
                                    width,
                                    height,
                                    color: token,
                                } => window.paint_quad(fill(
                                    Bounds::new(
                                        origin + point(px(x * scale), px(y * scale)),
                                        size(px(width * scale), px(height * scale)),
                                    ),
                                    color(token),
                                )),
                                Shape::Circle {
                                    x,
                                    y,
                                    radius,
                                    color: token,
                                } => {
                                    let points = (0..48)
                                        .map(|i| {
                                            let a = i as f32 * std::f32::consts::TAU / 48.;
                                            [x + radius * a.cos(), y + radius * a.sin()]
                                        })
                                        .collect::<Vec<_>>();
                                    paint_path(
                                        &points,
                                        origin,
                                        scale,
                                        0.,
                                        true,
                                        color(token),
                                        window,
                                    );
                                }
                                Shape::Line {
                                    x1,
                                    y1,
                                    x2,
                                    y2,
                                    width,
                                    color: token,
                                } => paint_path(
                                    &[[*x1, *y1], [*x2, *y2]],
                                    origin,
                                    scale,
                                    width * scale,
                                    false,
                                    color(token),
                                    window,
                                ),
                                Shape::Polyline {
                                    points,
                                    width,
                                    color: token,
                                } => paint_path(
                                    points,
                                    origin,
                                    scale,
                                    width * scale,
                                    false,
                                    color(token),
                                    window,
                                ),
                                Shape::Label {
                                    x,
                                    y,
                                    text,
                                    color: token,
                                } => paint_label(
                                    text.clone(),
                                    origin + point(px(x * scale), px(y * scale)),
                                    token,
                                    12. * scale.max(0.7),
                                    window,
                                    cx,
                                ),
                            }
                        }
                    });
                },
            )
            .size_full(),
        )
        .into_any_element()
}
