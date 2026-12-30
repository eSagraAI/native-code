//! Direct presentation port of AgentTranscript's ActivityPhaseGroup and PhaseStep.
use gpui::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, StyledText, Window, point, prelude::*,
};
use native_code_core::tool::{ToolCall, ToolState};
use std::collections::HashSet;

/// Shade a fixed glyph layout. Animated StyledText highlights change font-run
/// boundaries (and kerning/ligatures) as neighboring colors become equal.
pub(crate) fn shimmer(text: String, elapsed: f32) -> AnyElement {
    Shimmer {
        text: StyledText::new(text),
        elapsed,
    }
    .into_any_element()
}

struct Shimmer {
    text: StyledText,
    elapsed: f32,
}
impl IntoElement for Shimmer {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for Shimmer {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.text.request_layout(None, None, window, cx)
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // The sweep repaints its whole transcript, so it runs at 15fps.
        crate::pulse::request(crate::pulse::Rate::Half, window, cx);
        self.text.prepaint(None, None, bounds, state, window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        _: &mut App,
    ) {
        let layout = self.text.layout();
        let line_height = layout.line_height();
        // Both callers use a single truncated line; retain StyledText's layout
        // so overflow, font fallback and the plain-text geometry stay identical.
        let lines = layout.line_layouts();
        window.paint_layer(bounds, |window| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                for wrapped in &lines {
                    let line = &wrapped.unwrapped_layout;
                    let baseline = (line_height - line.ascent - line.descent) / 2. + line.ascent;
                    let width = f32::from(line.width).max(1.);
                    let center = -0.25 + (self.elapsed / 1.6).fract() * 1.5;
                    for run in &line.runs {
                        for glyph in &run.glyphs {
                            let x = f32::from(glyph.position.x + line.font_size * 0.25) / width;
                            let sweep = (1. - (x - center).abs() / (2. / 7.)).max(0.);
                            let origin = bounds.origin
                                + point(glyph.position.x, baseline + glyph.position.y);
                            if glyph.is_emoji {
                                let _ = window.paint_emoji(
                                    origin,
                                    run.font_id,
                                    glyph.id,
                                    line.font_size,
                                );
                            } else {
                                let _ = window.paint_glyph(
                                    origin,
                                    run.font_id,
                                    glyph.id,
                                    line.font_size,
                                    crate::theme::content(0.4 + 0.6 * sweep),
                                );
                            }
                        }
                    }
                }
            });
        });
    }
}

/// A work icon by name. `native-code` is the app's own logo, for its tools.
pub(crate) fn glyph(name: &'static str, side: f32) -> gpui::Div {
    if name == "native-code" {
        return gpui::div()
            .size(gpui::px(side))
            .flex_shrink_0()
            .child(gpui::img("native-code.png").size(gpui::px(side)));
    }
    gpui::div()
        .size(gpui::px(side))
        .flex_shrink_0()
        .child(crate::theme::icon(name, side))
}
pub(crate) fn file_icon(path: &str, side: f32) -> AnyElement {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    crate::file_icons::file_type_icon(name, false, false, side)
}
/// Everything `summary` needs from one tool call, computed once from the
/// cached tool facts so phase headers can update incrementally.
pub(crate) struct SummaryItem {
    action: String,
    target: String,
    connector_app: Option<String>,
    lookup: bool,
    visual: Option<native_code_core::tool::VisualStep>,
    failed: bool,
}
impl SummaryItem {
    pub(crate) fn from_call(tool: &ToolCall) -> Self {
        let connector = tool.connector();
        let (action, target) = if connector.is_some() {
            (String::new(), String::new())
        } else if tool.panel().is_some() {
            tool.summary()
        } else {
            let shown = tool.presentation();
            (shown.action, shown.target)
        };
        Self {
            action,
            target,
            connector_app: connector.map(|connector| connector.app_name),
            lookup: tool.is_connector_lookup(),
            visual: tool.visual_step(),
            failed: matches!(tool.state, ToolState::Failed | ToolState::Cancelled),
        }
    }
}

pub(crate) struct SummaryUndo {
    order_len: usize,
    connector_apps_len: usize,
    added_read: Option<String>,
    added_edit: Option<String>,
    searches: usize,
    read_calls: usize,
    edit_calls: usize,
    commands: usize,
    agents: usize,
    failed_agents: usize,
    connectors: usize,
    lookups: usize,
    others: usize,
    charts: usize,
    chart_steps: usize,
    last_kind: &'static str,
}

/// Incremental form of [`summary`]: a phase group adds its tools once and
/// derives its title from the accumulated counters.
#[derive(Default)]
pub(crate) struct SummaryState {
    order: Vec<&'static str>,
    reads: HashSet<String>,
    edits: HashSet<String>,
    searches: usize,
    read_calls: usize,
    edit_calls: usize,
    commands: usize,
    agents: usize,
    failed_agents: usize,
    connectors: usize,
    lookups: usize,
    connector_apps: Vec<String>,
    others: usize,
    charts: usize,
    chart_steps: usize,
    last_kind: &'static str,
}
impl SummaryState {
    pub(crate) fn add(&mut self, item: &SummaryItem) -> SummaryUndo {
        let kind = match item.action.as_str() {
            _ if item.visual.is_some() => "visual",
            _ if item.connector_app.is_some() => "connector",
            _ if item.lookup => "lookup",
            "Read" | "List" | "Search" | "Find" => "research",
            "Edit" | "Write" => "edit",
            "Run" => "run",
            "Agent" => "agent",
            _ => "other",
        };
        let mut undo = SummaryUndo {
            order_len: self.order.len(),
            connector_apps_len: self.connector_apps.len(),
            added_read: None,
            added_edit: None,
            searches: self.searches,
            read_calls: self.read_calls,
            edit_calls: self.edit_calls,
            commands: self.commands,
            agents: self.agents,
            failed_agents: self.failed_agents,
            connectors: self.connectors,
            lookups: self.lookups,
            others: self.others,
            charts: self.charts,
            chart_steps: self.chart_steps,
            last_kind: self.last_kind,
        };
        if !self.order.contains(&kind) {
            self.order.push(kind);
        }
        self.last_kind = kind;
        if let Some(step) = item.visual {
            self.chart_steps += 1;
            if step == native_code_core::tool::VisualStep::Show {
                self.charts += 1;
            }
            return undo;
        }
        if let Some(app) = &item.connector_app {
            self.connectors += 1;
            if !self.connector_apps.contains(app) {
                self.connector_apps.push(app.clone());
            }
            return undo;
        }
        if item.lookup {
            self.lookups += 1;
            return undo;
        }
        match item.action.as_str() {
            "Read" => {
                self.read_calls += 1;
                if self.reads.insert(item.target.clone()) {
                    undo.added_read = Some(item.target.clone());
                }
            }
            "Edit" | "Write" => {
                self.edit_calls += 1;
                if self.edits.insert(item.target.clone()) {
                    undo.added_edit = Some(item.target.clone());
                }
            }
            "Search" | "Find" | "List" => self.searches += 1,
            "Run" => self.commands += 1,
            "Agent" => {
                self.agents += 1;
                if item.failed {
                    self.failed_agents += 1;
                }
            }
            _ => self.others += 1,
        }
        undo
    }

    pub(crate) fn rollback(&mut self, undo: SummaryUndo) {
        self.order.truncate(undo.order_len);
        self.connector_apps.truncate(undo.connector_apps_len);
        if let Some(target) = undo.added_read {
            self.reads.remove(&target);
        }
        if let Some(target) = undo.added_edit {
            self.edits.remove(&target);
        }
        self.searches = undo.searches;
        self.read_calls = undo.read_calls;
        self.edit_calls = undo.edit_calls;
        self.commands = undo.commands;
        self.agents = undo.agents;
        self.failed_agents = undo.failed_agents;
        self.connectors = undo.connectors;
        self.lookups = undo.lookups;
        self.others = undo.others;
        self.charts = undo.charts;
        self.chart_steps = undo.chart_steps;
        self.last_kind = undo.last_kind;
    }

    pub(crate) fn finish(&self, live: bool) -> (String, &'static str) {
        let current = if live && !self.last_kind.is_empty() {
            self.last_kind
        } else {
            "think"
        };
        if self.failed_agents > 0 {
            return (
                if self.failed_agents == 1 {
                    "Subagent failed".into()
                } else {
                    format!("{} subagents failed", self.failed_agents)
                },
                "bot",
            );
        }
        let file_label = |paths: &HashSet<String>| {
            if paths.len() == 1 {
                paths
                    .iter()
                    .next()
                    .unwrap()
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .to_owned()
            } else {
                format!("{} files", paths.len())
            }
        };
        let title = self
            .order
            .iter()
            .map(|kind| {
                let live = *kind == current;
                match *kind {
                    "research" if self.searches > 0 && !self.reads.is_empty() => if live {
                        "Exploring the project"
                    } else {
                        "Explored the project"
                    }
                    .into(),
                    "research" if !self.reads.is_empty() => format!(
                        "{} {}",
                        if live { "Reading" } else { "Read" },
                        file_label(&self.reads)
                    ),
                    "research" => if live {
                        "Searching the project"
                    } else {
                        "Searched the project"
                    }
                    .into(),
                    "edit" => format!(
                        "{} {}",
                        if live { "Editing" } else { "Edited" },
                        file_label(&self.edits)
                    ),
                    "run" => format!(
                        "{} {}",
                        if live { "Running" } else { "Ran" },
                        if self.commands == 1 {
                            "a command".into()
                        } else {
                            format!("{} commands", self.commands)
                        }
                    ),
                    "visual" if self.charts == 0 => if live {
                        "Planning a chart"
                    } else {
                        "Planned a chart"
                    }
                    .into(),
                    "visual" => format!(
                        "{} {}",
                        if live { "Drawing" } else { "Drew" },
                        if self.charts == 1 {
                            "a chart".into()
                        } else {
                            format!("{} charts", self.charts)
                        }
                    ),
                    "connector" => {
                        let app = if self.connector_apps.len() == 1 {
                            self.connector_apps[0].clone()
                        } else {
                            format!("{} apps", self.connector_apps.len())
                        };
                        format!("{} {}", if live { "Using" } else { "Used" }, app)
                    }
                    "lookup" => if live {
                        "Checking connected apps"
                    } else {
                        "Checked connected apps"
                    }
                    .into(),
                    "agent" => format!(
                        "{} {}",
                        if live { "Running" } else { "Ran" },
                        if self.agents == 1 {
                            "a subagent".into()
                        } else {
                            format!("{} subagents", self.agents)
                        }
                    ),
                    _ => format!(
                        "{} {}",
                        if live { "Running" } else { "Ran" },
                        if self.others == 1 {
                            "a tool".into()
                        } else {
                            format!("{} tools", self.others)
                        }
                    ),
                }
            })
            .collect::<Vec<String>>()
            .join(" · ");
        // React breaks equal call counts towards edit, run, agent, then research.
        let mut dominant = "terminal";
        let mut most = 0;
        for (count, icon) in [
            (self.edit_calls, "pencil-line"),
            (self.commands, "terminal"),
            (self.agents, "bot"),
            (self.read_calls + self.searches, "search"),
            (self.connectors + self.lookups, "share"),
            (self.others, "terminal"),
            (self.chart_steps, "native-code"),
        ] {
            if count > most {
                most = count;
                dominant = icon;
            }
        }
        (title, dominant)
    }
}

pub(crate) fn summary(tools: &[ToolCall], live: bool) -> (String, &'static str) {
    let mut state = SummaryState::default();
    for tool in tools {
        let item = SummaryItem::from_call(tool);
        state.add(&item);
    }
    state.finish(live)
}
/// CSS .zen-phase-step: left 6px spine, 8px quarter curve, 20px content inset.
pub(crate) fn rail(last: bool) -> impl IntoElement {
    rail_branch(last, true)
}
pub(crate) fn rail_branch(last: bool, branch: bool) -> impl IntoElement {
    rail_branch_at(last, branch, 0.)
}
/// The same rail for a step whose content sits `offset` lower, as the
/// sidebar's `.orchestration-tree-step` does with its 2px padding.
pub(crate) fn rail_branch_at(last: bool, branch: bool, offset: f32) -> impl IntoElement {
    rail_from(6., last, branch, offset)
}
/// The rail under a work phase's tile, dropping from the tile's centre.
pub(crate) fn tile_rail(last: bool) -> impl IntoElement {
    rail_from(TILE_RAIL_X, last, true, 0.)
}
/// Where a 1px line under an activity tile starts so it is centred on the
/// tile: half a pixel either side of its middle, which lands on whole device
/// pixels on a 2x screen.
pub(crate) const TILE_RAIL_X: f32 = crate::tab_tile::ACTIVITY_TILE.w / 2. - 0.5;
/// [`tile_rail`] for a step that may not branch off it.
pub(crate) fn tile_rail_branch(last: bool, branch: bool) -> impl IntoElement {
    rail_from(TILE_RAIL_X, last, branch, 0.)
}
/// Children of a [`tile_rail`] start where the group's title does: past the
/// tile and its gap.
pub(crate) const TILE_RAIL_INDENT: f32 = crate::tab_tile::ACTIVITY_TILE.w + 8.;
fn rail_from(left: f32, last: bool, branch: bool, offset: f32) -> impl IntoElement {
    let color = crate::theme::rail_color();
    gpui::div()
        .absolute()
        .top_0()
        .left(gpui::px(left))
        .w(gpui::px(9.))
        .h_full()
        .child(
            gpui::div()
                .absolute()
                .top_0()
                .left_0()
                .w(gpui::px(1.))
                .map(|d| {
                    if last {
                        d.h(gpui::px(7. + offset))
                    } else {
                        d.h_full()
                    }
                })
                .bg(color),
        )
        .when(branch, |d| {
            d.child(
                gpui::svg()
                    .path("tool-branch")
                    .absolute()
                    .left_0()
                    .top(gpui::px(6. + offset))
                    .size(gpui::px(9.))
                    .text_color(color),
            )
        })
}

#[cfg(test)]
mod shimmer_tests {
    use super::*;
    use gpui::{Context, Render, TestAppContext, canvas, div, px};
    use std::{cell::RefCell, rc::Rc};

    struct Preview {
        elapsed: f32,
        geometry: Rc<RefCell<Option<(Pixels, String)>>>,
    }
    impl Render for Preview {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let elapsed = self.elapsed;
            let geometry = self.geometry.clone();
            div()
                .text_size(px(14.))
                .line_height(px(20.))
                .truncate()
                .child(
                    canvas(
                        move |_, window, cx| {
                            let text = "GPT-6.1-Sol working for 29s · office AV café 漢字";
                            let shimmer = Shimmer {
                                text: StyledText::new(text),
                                elapsed,
                            };
                            let layout = shimmer.text.layout().clone();
                            let mut shimmer = shimmer.into_any_element();
                            let available = gpui::size(
                                gpui::AvailableSpace::Definite(px(220.)),
                                gpui::AvailableSpace::MinContent,
                            );
                            let measured = shimmer.layout_as_root(available, window, cx);
                            let plain = StyledText::new(text);
                            let plain_layout = plain.layout().clone();
                            let plain = plain
                                .into_any_element()
                                .layout_as_root(available, window, cx);
                            assert_eq!(measured, plain);
                            let glyphs = |layout: &gpui::TextLayout| {
                                layout
                                    .line_layouts()
                                    .iter()
                                    .map(|line| format!("{:?}", line.unwrapped_layout.runs))
                                    .collect::<String>()
                            };
                            assert_eq!(glyphs(&layout), glyphs(&plain_layout));
                            *geometry.borrow_mut() = Some((measured.width, glyphs(&layout)));
                        },
                        |_, _, _, _| {},
                    )
                    .w_full()
                    .h(px(20.)),
                )
        }
    }
    #[gpui::test]
    fn sweep_preserves_plain_text_kerning_ligatures_and_glyph_positions(cx: &mut TestAppContext) {
        let geometry = Rc::new(RefCell::new(None));
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |_, cx| {
                cx.new(|_| Preview {
                    elapsed: 0.,
                    geometry: geometry.clone(),
                })
            })
            .unwrap()
        });
        let mut first = None;
        for elapsed in [0., 0.2, 0.6, 1., 1.59, 1.6] {
            window
                .update(cx, |view, _, cx| {
                    view.elapsed = elapsed;
                    cx.notify();
                })
                .unwrap();
            cx.refresh().unwrap();
            cx.run_until_parked();
            let current = geometry.borrow().clone().expect("shimmer was measured");
            if let Some(first) = &first {
                assert_eq!(first, &current);
            } else {
                first = Some(current);
            }
        }
    }
}

#[cfg(test)]
mod summary_tests {
    use super::*;

    fn connector(state: ToolState) -> ToolCall {
        let mut call = ToolCall::new("c", "connectors_execute");
        call.input = serde_json::json!({
            "tool_slug": "GMAIL_FETCH_EMAILS",
            "arguments": {"query": "invoice"}
        })
        .to_string();
        call.state = state;
        call
    }

    #[test]
    fn connector_phases_read_as_using_or_used_the_app() {
        assert_eq!(
            summary(&[connector(ToolState::Running)], true).0,
            "Using Gmail"
        );
        assert_eq!(
            summary(&[connector(ToolState::Completed)], false).0,
            "Used Gmail"
        );
    }
}
