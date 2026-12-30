use super::categories::CategoryEdit;
use super::*;
use crate::{
    pickers::{ModelList, ModelPicked},
    popover::{MenuAction, MenuItem, MenuStyle, Side},
    project_settings::{BackgroundDialog, Event as BackgroundEvent},
};
use gpui::{AnyView, Div, FontWeight, Stateful};
use native_code_core::bot::{Proactivity, QuietHours, heartbeat, proactivity::MAX_NOTES_PER_TURN};
use native_code_core::project_appearance::{MASCOTS, ProjectAppearance};
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum OverviewTab {
    Overview,
    Sessions,
    Habits,
    Documents,
    Changes,
    /// Integrated browser inside the Bot's details panel (capability-gated).
    Browser,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum SettingsSection {
    General,
    Soul,
    Memory,
    Skills,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Review,
    Session(i64),
    Document(String),
    Habit(String),
    NewHabit,
}
impl Route {
    pub(super) fn key(&self) -> String {
        match self {
            Self::Review => "review".into(),
            Self::Session(id) => format!("session:{id}"),
            Self::Document(id) => format!("document:{id}"),
            Self::Habit(id) => format!("habit:{id}"),
            Self::NewHabit => "new-habit".into(),
        }
    }
}
/// What a Bot's details panel showed when another Bot was opened.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PanelView {
    pub(super) tab: OverviewTab,
    pub(super) route: Option<Route>,
}
impl Default for PanelView {
    fn default() -> Self {
        Self {
            tab: OverviewTab::Overview,
            route: None,
        }
    }
}
impl PanelView {
    /// The view to show again, keeping only a page whose subject still exists.
    /// Reviews and habit pages depend on state reloaded per Bot, so they
    /// return to their tab's list.
    pub(super) fn restored(mut self, exists: impl Fn(&Route) -> bool) -> Self {
        self.route = self.route.filter(|route| {
            matches!(route, Route::Session(_) | Route::Document(_)) && exists(route)
        });
        self
    }
}
/// Where each heading comes among the children of the General settings.
pub(super) const RUNS_ON_HEADING: usize = 4;
pub(super) const WORKPLACE_HEADING: usize = 6;

impl Bots {
    pub(super) fn remember_panel_view(&mut self) {
        if let Some(id) = self.active.clone() {
            let view = PanelView {
                tab: self.overview_tab,
                route: self.route.clone(),
            };
            self.panel_views.insert(id, view);
        }
    }
    /// Restores `id`'s remembered view. Callers may be inside the Shell's own
    /// update, so whether a session still exists unarchived is checked after.
    /// A document listed by the chat may have been deleted from the shared
    /// store while `id` was inactive, so its record is checked there too.
    pub(super) fn restore_panel_view(&mut self, id: &str, cx: &mut Context<Self>) {
        let saved = self.panel_views.get(id).cloned().unwrap_or_default();
        let bot = self.roster.get(id);
        let view = saved.restored(|route: &Route| match route {
            Route::Session(_) => true,
            Route::Document(document) => {
                bot.is_some_and(|m| m.documents.iter().any(|d| &d.id == document))
            }
            _ => false,
        });
        self.panel_check = None;
        if let Some(Route::Document(document)) = view.route.clone()
            && !bot.is_some_and(|m| super::work::inline_document(m, &document))
        {
            let store = self.store.clone();
            let target = document.clone();
            let exists = cx
                .background_executor()
                .spawn(async move { locked(&store)?.bot_document(&target).map(|d| d.is_some()) });
            self.panel_check = Some(cx.spawn(async move |this, cx| {
                if exists.await == Ok(false) {
                    let _ = this.update(cx, |this, cx| this.forget_document(&document, cx));
                }
            }));
        }
        if let Some(Route::Session(session)) = view.route {
            self.panel_check = Some(cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| {
                    let live = this.owner.upgrade().is_some_and(|owner| {
                        owner
                            .read(cx)
                            .bot_session_views(cx)
                            .iter()
                            .any(|v| v.id == session && !v.archived)
                    });
                    if !live && this.route == Some(Route::Session(session)) {
                        this.route = None;
                        cx.notify();
                    }
                });
            }));
        }
        self.overview_tab = view.tab;
        self.overview_reveal = None;
        self.route = view.route;
    }
}
pub(super) struct OpenPicker {
    pub(super) menu: Entity<Menu>,
    pub(super) anchor: Anchor,
    pub(super) width: f32,
    pub(super) align: crate::popover::Align,
    pub(super) _events: Vec<Subscription>,
}
pub(super) fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .cursor_pointer()
        .flex()
        .items_center()
        .gap_1p5()
        .px_2p5()
        .py_1p5()
        .rounded_md()
        .text_size(px(12.))
        .text_color(content(0.8))
        .hover(|s| s.bg(content(0.08)).text_color(content(1.)))
        .child(label)
}
fn setting(label: &str, description: Option<&str>, control: AnyElement) -> Div {
    div()
        .min_h(px(48.))
        .flex()
        .items_center()
        .gap_4()
        .px_3()
        .py_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(content(0.9))
                        .child(label.to_string()),
                )
                .when_some(description, |d, text| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(20.))
                            .text_color(content(0.4))
                            .child(text.to_string()),
                    )
                }),
        )
        .child(
            div()
                .w(px(224.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_end()
                .pr_1p5()
                .text_size(px(12.))
                .text_color(content(0.85))
                .child(control),
        )
}
fn switch_setting(label: &str, description: &str, disabled: bool, control: AnyElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_2()
        .when(disabled, |d| d.opacity(0.4))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(20.))
                        .text_color(content(0.9))
                        .child(label.to_string()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .text_color(content(0.4))
                        .truncate()
                        .child(description.to_string()),
                ),
        )
        .child(control)
}
fn heading(title: &str, description: Option<&str>) -> Div {
    div()
        .pt_7()
        .pb_2()
        .px_1()
        .text_size(px(12.))
        .text_color(content(0.7))
        .font_weight(FontWeight::MEDIUM)
        .child(title.to_string())
        .when_some(description, |d, text| {
            d.child(
                div()
                    .line_height(px(20.))
                    .text_color(content(0.4))
                    .font_weight(FontWeight::NORMAL)
                    .child(text.to_string()),
            )
        })
}
/// The outlined, rounded card each Sub-agents, Documents and Habits row sits in.
pub(super) fn outlined<E: Styled + InteractiveElement>(element: E) -> E {
    element
        .rounded_xl()
        .border_1()
        .border_color(content(0.07))
        .bg(content(0.025))
        .hover(|s| s.bg(content(0.05)).border_color(content(0.14)))
}
enum AgentState {
    Working,
    NeedsInput,
    Idle(u64),
    Unavailable,
}
struct SubAgent<'a> {
    id: i64,
    title: String,
    harness: &'a str,
    /// The live session's model label, when it is loaded.
    model: Option<SharedString>,
    model_id: Option<&'a str>,
    place: String,
    branch: bool,
    state: AgentState,
}
/// A sub-agent the Bot started: who it is (model and provider) first, then
/// what it was asked to do and where.
fn sub_agent_card(agent: SubAgent) -> Stateful<Div> {
    let model = agent
        .model
        .unwrap_or_else(|| crate::pickers::cached_model_name_for(agent.harness, agent.model_id));
    // Claude models already say who made them.
    let model: SharedString = model
        .strip_prefix("Claude ")
        .map_or(model.clone(), |short| short.to_owned().into());
    let amber: gpui::Hsla = rgb(0xfbbf24).into();
    let (label, color, live): (String, gpui::Hsla, bool) = match agent.state {
        AgentState::Working => ("Working".into(), accent_color(), true),
        AgentState::NeedsInput => ("Needs approval".into(), amber, true),
        AgentState::Idle(at) => (
            native_code_core::time::relative(at, native_code_core::time::now_ms()),
            content(0.45),
            false,
        ),
        AgentState::Unavailable => ("Unavailable".into(), content(0.45), false),
    };
    let needs_input = matches!(agent.state, AgentState::NeedsInput);
    let id = agent.id;
    outlined(
        div()
            .id(("bot-launch", id as usize))
            .debug_selector(move || format!("bot-launch-{id}"))
            .role(Role::Button)
            .aria_label(format!("{}, {model}", agent.title)),
    )
    .when(needs_input, |d| {
        let mut c = amber;
        c.a = 0.45;
        d.border_color(c)
    })
    .when(matches!(agent.state, AgentState::Unavailable), |d| {
        d.opacity(0.5)
    })
    .flex_shrink_0()
    .px(px(10.))
    .py_2()
    .flex()
    .items_center()
    .gap_2p5()
    .child(
        div()
            .size(px(28.))
            .flex_shrink_0()
            .rounded_md()
            .bg(content(0.06))
            .flex()
            .items_center()
            .justify_center()
            .child(provider_icon(agent.harness, 16.)),
    )
    .child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            // What it was asked to do, and how it is doing.
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(content(1.))
                            .child(agent.title),
                    )
                    .child(
                        div()
                            .ml_auto()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_size(px(11.))
                            .text_color(color)
                            .when(live, |d| {
                                d.child(div().size(px(6.)).rounded_full().bg(color))
                            })
                            .child(label),
                    ),
            )
            // Which model runs it, and where.
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_2()
                    .text_size(px(11.))
                    .line_height(px(16.))
                    .text_color(content(0.5))
                    .child(div().min_w_0().truncate().child(model))
                    .child(
                        div()
                            .ml_auto()
                            .min_w_0()
                            .max_w(px(160.))
                            .flex()
                            .items_center()
                            .gap_1()
                            .text_color(content(0.4))
                            .child(
                                icon(
                                    if agent.branch {
                                        "git-branch"
                                    } else {
                                        "folder-01"
                                    },
                                    11.,
                                )
                                .text_color(content(0.4)),
                            )
                            .child(div().min_w_0().truncate().child(agent.place)),
                    ),
            ),
    )
}
fn card() -> Div {
    div()
        .rounded_xl()
        .border_1()
        .border_color(content(0.04))
        .overflow_hidden()
        .bg(content(0.02))
        .flex()
        .flex_col()
}
/// BotOverview's search row above the Sessions, Habits and Documents lists.
pub(super) fn search_bar(field: Entity<Input>) -> Div {
    div()
        .h(px(36.))
        .flex_shrink_0()
        .px_2()
        .border_b_1()
        .border_color(crate::right_panel::stroke())
        .flex()
        .items_center()
        .gap_2()
        .child(icon("search", 12.))
        .child(div().flex_1().min_w_0().child(field))
}
/// Whether `haystack` contains `query`, ignoring case and surrounding spaces.
pub(super) fn matches_query(query: &str, haystack: &str) -> bool {
    haystack
        .to_lowercase()
        .contains(&query.trim().to_lowercase())
}
/// botPanelParts' EmptyState: an icon over a short, centred note.
pub(super) fn empty_state(glyph: &'static str, message: &str) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .px_6()
        .py_10()
        .text_center()
        .child(icon(glyph, 18.).text_color(content(0.55)))
        .child(
            div()
                .max_w(px(288.))
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(content(0.55))
                .child(message.to_string()),
        )
        .into_any_element()
}
fn empty(message: &str) -> AnyElement {
    div()
        .px_5()
        .py_8()
        .text_size(px(12.))
        .line_height(px(20.))
        .text_color(content(0.45))
        .child(message.to_string())
        .into_any_element()
}
struct LookChanged {
    bot: Bot,
}
/// Enter in the name field: BotMenu commits the name and closes.
struct LookSubmitted;
struct LookEditor {
    bot: Bot,
    name: Entity<Input>,
    color: Entity<Input>,
    settings: bool,
    custom_open: bool,
    custom: Entity<super::color_picker::ColorPicker>,
    focus: gpui::FocusHandle,
    _events: Vec<Subscription>,
}
impl EventEmitter<LookChanged> for LookEditor {}
impl EventEmitter<LookSubmitted> for LookEditor {}

/// Compose a stored mascot string from an avatar id and an optional
/// expression id (`<avatar>~<expression>`), preserving the current expression
/// when only the avatar changes and vice versa.
fn compose_mascot(avatar_id: &str, expression_id: Option<&str>) -> String {
    match expression_id {
        Some(expression) if !expression.is_empty() => {
            format!(
                "{avatar_id}{}{expression}",
                native_code_core::project_appearance::EXPRESSION_SEPARATOR
            )
        }
        _ => avatar_id.to_string(),
    }
}

impl LookEditor {
    /// The Bloub catalog rows: plush characters, flat shapes and resting
    /// expressions, each with a live avatar preview. Added below the legacy
    /// MASCOTS grid so existing pickers keep their layout; the selected cell
    /// animates on the shared pulse clock.
    fn bloub_controls(&self, cx: &mut Context<Self>, compact: bool) -> impl IntoElement {
        use native_code_core::bloub::{ExpressionId, PlushCharacterId, ShapeId};
        use native_code_core::project_appearance::split_mascot_expression;

        let (current_avatar, current_expression) = split_mascot_expression(&self.bot.mascot);
        let current_expression = current_expression.unwrap_or("");
        let cell = if compact { 32.0 } else { 48.0 };
        let avatar_side = if compact { 20.0 } else { 32.0 };
        let color = self.bot.color;

        // Resolve what the current mascot points at, so the right cell shows
        // as selected even when the id is a legacy name.
        let resolved = native_code_core::bloub::resolve_bloub_avatar(current_avatar);
        let selected_plush = match resolved {
            Some(native_code_core::bloub::BloubAvatar::Plush(c)) => Some(c),
            _ => None,
        };
        let selected_flat = match resolved {
            Some(native_code_core::bloub::BloubAvatar::Flat(s)) => Some(s),
            _ => None,
        };

        let pick = |this: &mut Self, avatar_id: String, cx: &mut Context<Self>| {
            let (_, expr) = split_mascot_expression(&this.bot.mascot);
            this.bot.mascot = compose_mascot(&avatar_id, expr);
            cx.emit(LookChanged {
                bot: this.bot.clone(),
            });
            cx.notify();
        };
        let pick_expression = |this: &mut Self, expression_id: &str, cx: &mut Context<Self>| {
            let (avatar, _) = split_mascot_expression(&this.bot.mascot);
            this.bot.mascot = compose_mascot(avatar, Some(expression_id));
            cx.emit(LookChanged {
                bot: this.bot.clone(),
            });
            cx.notify();
        };

        let row_label = |text: &'static str| {
            div()
                .px_1()
                .text_size(px(10.))
                .text_color(content(0.4))
                .child(text)
        };

        let button =
            |id: gpui::ElementId,
             label: String,
             selected: bool,
             mascot_id: String,
             expression: Option<native_code_core::bloub::Expression>| {
                let preview_id = mascot_id.clone();
                div()
                    .id(id)
                    .role(Role::RadioButton)
                    .aria_label(label)
                    .aria_selected(selected)
                    .h(px(cell))
                    .flex_1()
                    .min_w_0()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(selected, |d| {
                        d.bg(content(0.1)).border_1().border_color(content(0.2))
                    })
                    .when(!selected, |d| d.hover(|s| s.bg(content(0.06))))
                    .child(match expression {
                        Some(expr) => avatar::avatar_with_expression(
                            &preview_id,
                            color,
                            "idle",
                            avatar_side,
                            !selected,
                            expr,
                        ),
                        None => avatar::avatar(&preview_id, color, "idle", avatar_side, !selected),
                    })
            };

        div()
            .flex()
            .flex_col()
            .gap_1()
            // Plush characters.
            .child(row_label("Plush"))
            .child(
                div()
                    .id("bot-plush-options")
                    .role(Role::RadioGroup)
                    .aria_label("Plush character")
                    .px_1()
                    .flex()
                    .gap_1()
                    .children(
                        PlushCharacterId::ALL
                            .iter()
                            .enumerate()
                            .map(|(ix, character)| {
                                let id = format!("plush:{}", character.id());
                                let selected = selected_plush == Some(*character);
                                button(
                                    ("bot-plush", ix).into(),
                                    character.id().to_string(),
                                    selected,
                                    id.clone(),
                                    None,
                                )
                                .debug_selector(move || format!("bot-plush-{ix}"))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| pick(this, id.clone(), cx)),
                                )
                            }),
                    ),
            )
            // Flat shapes, two rows of seven.
            .child(row_label("Flat"))
            .child(
                div()
                    .id("bot-flat-options")
                    .role(Role::RadioGroup)
                    .aria_label("Flat shape")
                    .px_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(ShapeId::ALL.chunks(7).enumerate().map(|(row, shapes)| {
                        div().flex().gap_1().children(shapes.iter().enumerate().map(
                            |(col, shape)| {
                                let ix = row * 7 + col;
                                let id = format!("flat:{}", shape.id());
                                let selected = selected_flat == Some(*shape);
                                button(
                                    ("bot-flat", ix).into(),
                                    shape.id().to_string(),
                                    selected,
                                    id.clone(),
                                    None,
                                )
                                .debug_selector(move || format!("bot-flat-{ix}"))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| pick(this, id.clone(), cx)),
                                )
                            },
                        ))
                    })),
            )
            // Resting expressions, two rows of eight.
            .child(row_label("Expression"))
            .child(
                div()
                    .id("bot-expression-options")
                    .role(Role::RadioGroup)
                    .aria_label("Expression")
                    .px_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(
                        ExpressionId::ALL
                            .chunks(8)
                            .enumerate()
                            .map(|(row, expressions)| {
                                div()
                                    .flex()
                                    .gap_1()
                                    .children(expressions.iter().enumerate().map(
                                        |(col, expression)| {
                                            let ix = row * 8 + col;
                                            let selected = current_expression == expression.id();
                                            let expr = expression.expression();
                                            button(
                                                ("bot-expression", ix).into(),
                                                expression.id().to_string(),
                                                selected,
                                                current_avatar.to_string(),
                                                Some(expr),
                                            )
                                            .debug_selector(move || format!("bot-expression-{ix}"))
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    pick_expression(this, expression.id(), cx)
                                                }),
                                            )
                                        },
                                    ))
                            }),
                    ),
            )
    }
}

impl LookEditor {
    fn new(bot: Bot, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            let mut f = Input::field("Bot name", bot.label(), content(0.45), cx);
            f.set_text(bot.name.clone(), cx);
            f
        });
        let color = cx.new(|cx| {
            let mut f = Input::field("Custom Bot color", "#rrggbb", content(0.4), cx);
            f.set_text(format!("#{:06x}", bot.color), cx);
            f
        });
        let custom = cx.new(|cx| super::color_picker::ColorPicker::new(bot.color, cx));
        let events = vec![
            cx.subscribe(
                &custom,
                |this, _, event: &super::color_picker::Picked, cx| {
                    this.bot.color = event.0;
                    this.color.update(cx, |field, cx| {
                        field.set_text(format!("#{:06x}", event.0), cx)
                    });
                    cx.emit(LookChanged {
                        bot: this.bot.clone(),
                    });
                    cx.notify();
                },
            ),
            cx.subscribe(&name, |this, input, _: &input::Changed, cx| {
                this.bot.name = input.read(cx).content.chars().take(40).collect();
                cx.emit(LookChanged {
                    bot: this.bot.clone(),
                });
            }),
            cx.subscribe(&name, |_, _, _: &input::Submitted, cx| {
                cx.emit(LookSubmitted)
            }),
            cx.subscribe(&color, |this, input, _: &input::Changed, cx| {
                let text = input.read(cx).content.trim();
                if text.len() == 7
                    && let Ok(color) = u32::from_str_radix(text.trim_start_matches('#'), 16)
                {
                    this.bot.color = color;
                    this.custom
                        .update(cx, |picker, cx| picker.set_color(color, cx));
                    cx.emit(LookChanged {
                        bot: this.bot.clone(),
                    });
                    cx.notify();
                }
            }),
        ];
        Self {
            bot,
            name,
            color,
            settings: false,
            custom_open: false,
            custom,
            focus: cx.focus_handle(),
            _events: events,
        }
    }
}
impl gpui::Render for LookEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.settings {
            return self.settings_controls(cx);
        }
        // BotMenu: the name, MascotPicker and the inline ColorPicker, each
        // ten columns wide.
        const COLOR_NAMES: [&str; 9] = [
            "Blue", "Coral", "Yellow", "Green", "Pink", "Purple", "Teal", "Orange", "Indigo",
        ];
        let preset = bot::COLORS_BOT.contains(&self.bot.color);
        let swatch = |id: gpui::ElementId, label: SharedString, ring: bool, dot: AnyElement| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .aria_selected(ring)
                .flex_1()
                .min_w_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .size(px(20.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(ring, |d| d.border_2().border_color(content(0.8)))
                        .child(dot),
                )
        };
        div()
            .w_full()
            .child(
                div()
                    .debug_selector(|| "bot-options-name".into())
                    .mb_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(content(0.1))
                    .bg(content(0.05))
                    .text_size(px(13.))
                    .child(self.name.clone()),
            )
            .child(
                div()
                    .mb_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id("bot-mascot-options")
                            .role(Role::RadioGroup)
                            .aria_label("Avatar")
                            .px_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(MASCOTS.chunks(8).enumerate().map(|(row, names)| {
                                div()
                                    .flex()
                                    .gap(px(2.))
                                    .children(names.iter().enumerate().map(|(col, name)| {
                                        let ix = row * 8 + col;
                                        let selected = self.bot.mascot == *name;
                                        div()
                                            .id(("bot-mascot", ix))
                                            .debug_selector(move || format!("bot-mascot-{ix}"))
                                            .role(Role::RadioButton)
                                            .aria_label(*name)
                                            .aria_selected(selected)
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(32.))
                                            .rounded_md()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(selected, |d| {
                                                d.bg(content(0.1))
                                                    .border_1()
                                                    .border_color(content(0.2))
                                            })
                                            .when(!selected, |d| d.hover(|s| s.bg(content(0.06))))
                                            .child(avatar::avatar(
                                                name,
                                                self.bot.color,
                                                "idle",
                                                20.,
                                                !selected,
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.bot.mascot = (*name).into();
                                                cx.emit(LookChanged {
                                                    bot: this.bot.clone(),
                                                });
                                                cx.notify();
                                            }))
                                    }))
                            })),
                    )
                    .child(self.bloub_controls(cx, true))
                    .child(
                        div()
                            .id("bot-color-options")
                            .role(Role::Group)
                            .aria_label("Color")
                            .child(
                                div()
                                    .px_1()
                                    .flex()
                                    .gap(px(2.))
                                    .children(bot::COLORS_BOT.into_iter().enumerate().map(
                                        |(ix, color)| {
                                            swatch(
                                                ("bot-color", ix).into(),
                                                COLOR_NAMES[ix].into(),
                                                self.bot.color == color,
                                                div()
                                                    .size(px(14.))
                                                    .rounded_full()
                                                    .bg(rgb(color))
                                                    .into_any_element(),
                                            )
                                            .debug_selector(move || format!("bot-color-{ix}"))
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.bot.color = color;
                                                    this.custom_open = false;
                                                    this.custom.update(cx, |picker, cx| {
                                                        picker.set_color(color, cx)
                                                    });
                                                    cx.emit(LookChanged {
                                                        bot: this.bot.clone(),
                                                    });
                                                    cx.notify();
                                                }),
                                            )
                                        },
                                    ))
                                    .child(
                                        swatch(
                                            "bot-custom-color".into(),
                                            "Custom color".into(),
                                            !preset || self.custom_open,
                                            div()
                                                .relative()
                                                .size(px(14.))
                                                .rounded_full()
                                                .overflow_hidden()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .map(|d| {
                                                    if preset {
                                                        d.child(
                                                            div().absolute().inset_0().child(
                                                                super::color_picker::spectrum(),
                                                            ),
                                                        )
                                                        .child(
                                                            icon("pipette", 8.)
                                                                .relative()
                                                                .text_color(gpui::white()),
                                                        )
                                                    } else {
                                                        d.bg(rgb(self.bot.color))
                                                    }
                                                })
                                                .into_any_element(),
                                        )
                                        .debug_selector(|| "bot-custom-color".into())
                                        .aria_expanded(self.custom_open)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.custom_open = !this.custom_open;
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            )
                            .when(self.custom_open, |d| {
                                d.child(div().px_1().pt_2().child(self.custom.clone()))
                            }),
                    ),
            )
            .into_any_element()
    }
}
impl LookEditor {
    fn settings_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        const COLOR_NAMES: [&str; 9] = [
            "Blue", "Coral", "Yellow", "Green", "Pink", "Purple", "Teal", "Orange", "Indigo",
        ];
        div()
            .id("bot-settings-look-picker")
            .debug_selector(|| "bot-settings-look-picker".into())
            .role(Role::Dialog)
            .aria_label("Avatar and color")
            .track_focus(&self.focus)
            .p_3()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id("bot-mascot-options")
                    .role(Role::RadioGroup)
                    .aria_label("Avatar")
                    .px_1()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(MASCOTS.chunks(8).enumerate().map(|(row, names)| {
                        div().flex().gap_1().children(names.iter().enumerate().map(
                            |(col, name)| {
                                let selected = self.bot.mascot == *name;
                                div()
                                    .id(("settings-mascot", row * 8 + col))
                                    .role(Role::RadioButton)
                                    .aria_label(*name)
                                    .aria_selected(selected)
                                    .h(px(48.))
                                    .flex_1()
                                    .min_w_0()
                                    .rounded_lg()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(selected, |d| {
                                        d.bg(content(0.1)).border_1().border_color(content(0.2))
                                    })
                                    .hover(|d| d.bg(content(0.06)))
                                    .child(avatar::avatar(
                                        name,
                                        self.bot.color,
                                        "idle",
                                        32.,
                                        !selected,
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.bot.mascot = (*name).into();
                                        cx.emit(LookChanged {
                                            bot: this.bot.clone(),
                                        });
                                        cx.notify();
                                    }))
                            },
                        ))
                    })),
            )
            .child(div().h(px(1.)).bg(content(0.1)))
            .child(self.bloub_controls(cx, false))
            .child(div().h(px(1.)).bg(content(0.1)))
            .child(
                div()
                    .id("bot-color-options")
                    .role(Role::Group)
                    .aria_label("Color")
                    .px_1()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children((0..2).map(|row| {
                        div().flex().justify_between().children((0..5).map(|col| {
                            let index = row * 5 + col;
                            if index < 9 {
                                let color = bot::COLORS_BOT[index];
                                let selected = self.bot.color == color;
                                div()
                                    .id(("settings-color", index))
                                    .role(Role::Button)
                                    .aria_label(COLOR_NAMES[index])
                                    .aria_selected(selected)
                                    .size(px(36.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .child(
                                        div()
                                            .size(px(32.))
                                            .rounded_full()
                                            .border_2()
                                            .border_color(if selected {
                                                content(0.8)
                                            } else {
                                                content(0.)
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                div().size(px(28.)).rounded_full().bg(rgb(color)),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.bot.color = color;
                                        this.custom_open = false;
                                        this.custom
                                            .update(cx, |picker, cx| picker.set_color(color, cx));
                                        this.color.update(cx, |f, cx| {
                                            f.set_text(format!("#{color:06x}"), cx)
                                        });
                                        cx.emit(LookChanged {
                                            bot: this.bot.clone(),
                                        });
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            } else {
                                div()
                                    .id("settings-custom-color")
                                    .role(Role::Button)
                                    .aria_label("Custom color")
                                    .size(px(36.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .child(
                                        div()
                                            .size(px(28.))
                                            .rounded_full()
                                            .when(!bot::COLORS_BOT.contains(&self.bot.color), |d| {
                                                d.bg(rgb(self.bot.color))
                                            })
                                            .when(bot::COLORS_BOT.contains(&self.bot.color), |d| {
                                                d.child(
                                                    div()
                                                        .absolute()
                                                        .inset_0()
                                                        .child(super::color_picker::spectrum()),
                                                )
                                            })
                                            .relative()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                icon("pipette", 14.)
                                                    .relative()
                                                    .text_color(gpui::white()),
                                            ),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.custom_open = !this.custom_open;
                                        cx.notify();
                                    }))
                                    .into_any_element()
                            }
                        }))
                    })),
            )
            .when(self.custom_open, |d| {
                d.child(div().px_1().pt_2().child(self.custom.clone()))
            })
            .into_any_element()
    }
}
impl Bots {
    pub(super) fn open_settings_look(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.roster.get(id).cloned() else {
            return;
        };
        let editor = cx.new(|cx| {
            let mut editor = LookEditor::new(bot, cx);
            editor.settings = true;
            editor
        });
        let focus = editor.read(cx).focus.clone();
        let changed = cx.subscribe(&editor, |this, _, event: &LookChanged, cx| {
            if let Some(bot) = this.roster.get_mut(&event.bot.id) {
                bot.mascot = event.bot.mascot.clone();
                bot.color = event.bot.color;
            }
            this.configure_chat(&event.bot.id, cx);
            this.save(cx);
        });
        let menu = cx.new(|cx| {
            Menu::new(
                "Avatar and color",
                vec![MenuItem::Custom(editor.into(), focus)],
                window,
                cx,
            )
            .width(272.)
        });
        let closed = cx.subscribe(&menu, |this, _, _: &MenuEvent, cx| {
            this.picker = None;
            cx.notify();
        });
        let anchor = Anchor::Slot(self.settings_anchor.clone());
        self.picker = Some(OpenPicker {
            menu,
            anchor,
            width: 272.,
            align: crate::popover::Align::Center,
            _events: vec![changed, closed],
        });
        cx.notify();
    }
    pub(super) fn field(
        &mut self,
        key: &str,
        label: &str,
        text: String,
        multi: bool,
        cx: &mut Context<Self>,
    ) -> Entity<Input> {
        if let Some(field) = self.fields.get(key) {
            return field.clone();
        }
        let label = label.to_string();
        let field = cx.new(|cx| {
            let mut f = if multi {
                Input::markdown_editor(&label, cx)
            } else if key == "memory-fact" || key.starts_with("memory-edit:") {
                Input::memory_fact(&label, cx)
            } else {
                Input::field(label.clone(), label.clone(), content(0.35), cx)
            };
            f.set_font_size(if key == "memory-fact" || key.starts_with("memory-edit:") {
                12.
            } else {
                13.
            });
            f.set_placeholder(label, cx);
            f.set_text(text, cx);
            f
        });
        let key_owned = key.to_string();
        self.observations.push(
            cx.subscribe(&field, move |this, input, _: &input::Changed, cx| {
                if key_owned == "bot-name" {
                    let name = input.read(cx).content.trim().chars().take(40).collect();
                    if let Some(id) = this.active.clone() {
                        if let Some(bot) = this.roster.get_mut(&id) {
                            bot.name = name;
                        }
                        this.configure_chat(&id, cx);
                        this.save(cx);
                    }
                }
                cx.notify();
            }),
        );
        self.fields.insert(key.into(), field.clone());
        field
    }
    pub(super) fn value(&self, key: &str, cx: &App) -> String {
        self.fields
            .get(key)
            .map(|f| f.read(cx).content.to_string())
            .unwrap_or_default()
    }
    /// The Bot chat's minimal topbar: on the left the Bot's live avatar and
    /// name (opening its profile) plus a New thread action; on the right the
    /// pin toggle and tools panel button. Model and effort stay in the
    /// composer, where the message is written. Sits flat on the chat surface
    /// without a heavy border.
    pub(super) fn topbar(&mut self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let profile = bot.id.clone();
        let chat = self.selected_chat(&bot.id);
        let state = chat
            .as_ref()
            .map(|view| view.read(cx).bot_state())
            .unwrap_or("idle");
        let avatar_state = if state == "idle" { "idle" } else { state };
        let pinned = bot.pinned;
        let reduced = cx.reduce_motion();
        let semantic = crate::status::State::from_bot_state(state);
        let working = semantic.is_active();
        let owner = self.owner.clone();
        let new_owner = owner.clone();
        let new_id = bot.id.clone();
        let pin_id = bot.id.clone();
        let dot_color = super::floating::status_fill(state, bot.color);
        let avatar_dot_id = SharedString::from(format!("bot-topbar-dot-{}", bot.id));
        let status_dot_id = SharedString::from(format!("bot-chat-status-dot-{}", bot.id));
        let workers_count = chat
            .as_ref()
            .map(|view| view.read(cx).workers(cx).len())
            .unwrap_or(0);
        let profile_button = div()
            .id("bot-profile-button")
            .debug_selector(|| "bot-profile-button".into())
            .role(Role::Button)
            .aria_label("Bot profile and settings")
            .cursor_pointer()
            .group("bot-topbar-profile")
            .h(px(32.))
            .pl(px(2.))
            .pr(px(6.))
            .rounded_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .hover(|s| s.bg(content(0.06)))
            .child(
                div()
                    .size(px(26.))
                    .relative()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(content(0.06))
                    .child(super::avatar::avatar(
                        &bot.mascot,
                        bot.color,
                        avatar_state,
                        22.,
                        false,
                    ))
                    .when(working, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-2.))
                                .bottom(px(-2.))
                                .size(px(12.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(chat_surface())
                                .child(crate::status::pulse_dot(
                                    avatar_dot_id,
                                    dot_color,
                                    true,
                                    reduced,
                                    6.,
                                )),
                        )
                    }),
            )
            .child(
                div()
                    .max_w(px(140.))
                    .truncate()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(content(0.95))
                    .child(bot.label()),
            )
            .when(!matches!(state, "idle" | "done"), |d| {
                d.child(
                    crate::status::chip_labeled(
                        status_dot_id,
                        semantic,
                        crate::shell::bot_word(state),
                        reduced,
                    )
                    .debug_selector(|| "bot-chat-status".into()),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_profile(&profile, window, cx);
            }));
        div()
            .id("bot-topbar")
            .debug_selector(|| "bot-topbar".into())
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(44.))
            .px(px(14.))
            .flex()
            .items_center()
            .gap_2()
            .bg(chat_surface())
            .child(profile_button)
            .child(self.chat_selector(bot, cx))
            .child(
                div()
                    .id("bot-topbar-new")
                    .debug_selector(|| "bot-topbar-new".into())
                    .role(Role::Button)
                    .aria_label("New thread")
                    .cursor_pointer()
                    .size(px(26.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(content(0.05))
                    .hover(|s| s.bg(content(0.12)))
                    .child(icon("plus", 14.).text_color(content(0.55)))
                    .tooltip(move |_, cx| {
                        let label = if cfg!(target_os = "macos") {
                            "New thread (⌘T)"
                        } else {
                            "New thread (Ctrl+T)"
                        };
                        cx.new(move |_| crate::shell::icon_rail::RailTooltip(label.to_owned()))
                            .into()
                    })
                    .on_click(cx.listener(move |_, _, window, cx| {
                        if let Some(owner) = new_owner.upgrade() {
                            owner.update(cx, |shell, cx| {
                                shell.request_new_thread_for_bot(new_id.clone(), window, cx);
                            });
                        }
                    })),
            )
            .child(div().flex_1())
            .child(match self.machine_chip(bot, cx) {
                Some(chip) => chip,
                None => self.workplace_chip(bot, cx),
            })
            .child(
                div()
                    .id("bot-topbar-workers")
                    .debug_selector(|| "bot-topbar-workers".into())
                    .role(Role::Button)
                    .aria_label(if workers_count > 0 {
                        format!("Workers and background jobs, {workers_count}")
                    } else {
                        "Workers and background jobs".to_owned()
                    })
                    .focusable()
                    .tab_stop(true)
                    .focus(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .bg(content(if workers_count > 0 { 0.07 } else { 0.04 }))
                    .hover(|s| s.bg(content(0.1)))
                    .child(icon("response-activity", 14.).text_color(content(0.6)))
                    .when(workers_count > 0, |d| {
                        d.child(
                            div()
                                .debug_selector(|| "bot-topbar-workers-count".into())
                                .text_size(px(11.))
                                .line_height(px(16.))
                                .font_features(crate::status::tabular())
                                .text_color(content(0.62))
                                .child(workers_count.to_string()),
                        )
                    })
                    .child(self.workers_anchor.probe())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.open_workers_menu(window, cx)),
                    ),
            )
            .child(
                div()
                    .id("bot-topbar-pin")
                    .debug_selector(|| "bot-topbar-pin".into())
                    .role(Role::Button)
                    .aria_label(if pinned { "Unpin bot" } else { "Pin bot" })
                    .cursor_pointer()
                    .size(px(28.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(pinned, |d| d.bg(content(0.08)))
                    .hover(|s| s.bg(content(0.1)))
                    .child(
                        icon(if pinned { "pin-off" } else { "pin" }, 15.)
                            .text_color(content(if pinned { 0.9 } else { 0.55 })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_pin(&pin_id, cx);
                    })),
            )
            .child(
                div()
                    .id("bot-topbar-panel")
                    .debug_selector(|| "bot-topbar-panel".into())
                    .role(Role::Button)
                    .aria_label("Toggle tools panel")
                    .cursor_pointer()
                    .size(px(28.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(content(0.1)))
                    .child(icon("panel-right", 17.).text_color(content(0.55)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let owner = owner.clone();
                        cx.spawn(async move |_, cx| {
                            let _ = owner.update_in(cx, |shell, window, cx| {
                                shell.toggle_right_panel(window, cx)
                            });
                        })
                        .detach();
                    })),
            )
            .into_any_element()
    }
    /// Opens the Workers popover from the chat header: live background tasks
    /// and recent job/process notices of this chat. Picking a recent job opens
    /// its detail in the transcript; a live task scrolls back to the shelf.
    fn open_workers_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.selected_chat(&self.active.clone().unwrap_or_default());
        let entries = chat
            .as_ref()
            .map(|view| view.read(cx).workers(cx))
            .unwrap_or_default();
        let mut items: Vec<MenuItem> = vec![MenuItem::Header("Workers & background jobs".into())];
        if entries.is_empty() {
            items.push(
                MenuAction::new("worker-none", "No background jobs")
                    .description("Jobs and processes started in this chat appear here")
                    .icon("terminal")
                    .disabled(true)
                    .into(),
            );
        } else {
            let active: Vec<_> = entries
                .iter()
                .filter(|entry| entry.source.is_none())
                .collect();
            let recent: Vec<_> = entries
                .iter()
                .filter(|entry| entry.source.is_some())
                .collect();
            if !active.is_empty() {
                items.push(MenuItem::Header("Running now".into()));
                for entry in active {
                    let mut description = entry.state.label().to_owned();
                    if !entry.meta.is_empty() {
                        description.push_str(" · ");
                        description.push_str(&entry.meta);
                    }
                    if let Some(command) = &entry.command {
                        let line = command.lines().next().unwrap_or("").trim();
                        if !line.is_empty() {
                            description.push_str(" · ");
                            description.push_str(line);
                        }
                    }
                    items.push(
                        MenuAction::new(format!("worker-latest:{}", entry.id), entry.title.clone())
                            .description(description)
                            .icon(entry.state.glyph())
                            .icon_color(entry.state.tone())
                            .into(),
                    );
                }
            }
            if !recent.is_empty() {
                items.push(MenuItem::Header("Recent".into()));
                for entry in recent {
                    let source = entry.source.unwrap_or_default();
                    let mut description = entry.state.label().to_owned();
                    if !entry.meta.is_empty() {
                        description.push_str(" · ");
                        description.push_str(&entry.meta);
                    }
                    if let Some(command) = &entry.command {
                        let line = command.lines().next().unwrap_or("").trim();
                        if !line.is_empty() {
                            description.push_str(" · ");
                            description.push_str(line);
                        }
                    }
                    items.push(
                        MenuAction::new(format!("worker-open:{source}"), entry.title.clone())
                            .description(description)
                            .icon(entry.state.glyph())
                            .icon_color(entry.state.tone())
                            .into(),
                    );
                }
            }
        }
        let menu = cx.new(|cx| {
            Menu::new("Workers", items, window, cx)
                .width(360.)
                .style(MenuStyle::Group)
        });
        let chat_for_action = chat.clone();
        let picked = cx.subscribe(&menu, move |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(action, _) = event {
                if let Some(source) = action
                    .strip_prefix("worker-open:")
                    .and_then(|value| value.parse::<usize>().ok())
                {
                    if let Some(chat) = chat_for_action.as_ref() {
                        chat.update(cx, |conv, cx| conv.open_worker_detail(source, cx));
                    }
                } else if action.starts_with("worker-latest")
                    && let Some(chat) = chat_for_action.as_ref()
                {
                    chat.update(cx, |conv, cx| conv.focus_workers(cx));
                }
                this.picker = None;
                cx.notify();
            }
        });
        let closed = cx.subscribe(&menu, |this, _, _: &MenuEvent, cx| {
            this.picker = None;
            cx.notify();
        });
        self.menu = None;
        self.profile = None;
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.workers_anchor.clone()),
            width: 360.,
            align: crate::popover::Align::Start,
            _events: vec![picked, closed],
        });
        cx.notify();
    }
    pub(super) fn select_overview(&mut self, tab: OverviewTab, cx: &mut Context<Self>) {
        if tab != OverviewTab::Changes {
            self.pause_changes(cx);
        }
        if self.route.is_some() {
            self.save_open_file(cx);
            self.route = None;
            cx.notify();
        }
        if self.overview_tab != tab {
            self.overview_reveal =
                Some(crate::project_tabs::TabReveal::new(tab, self.overview_tab));
            self.overview_tab = tab;
            cx.notify();
        }
    }
    /// BotSidebarHeader lives in the base page, so routed pages replace its
    /// tabs and close control together with the overview body.
    pub(super) fn original_overview_header(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = self.owner.clone();
        div()
            .id("original-bot-overview-header")
            .debug_selector(|| "original-bot-overview-header".into())
            .h(px(40.))
            .flex_shrink_0()
            // BotSidebarHeader's pl-4 and OverviewTabs' -ml-2 combine
            // into an 8px inset, keeping the tab icons aligned with actions.
            .pl(px(8.))
            // The window's top-right corner: clear of client-drawn controls.
            .pr(px(12. + crate::shell::corner_controls_width(window)))
            .border_b_1()
            .border_color(content(0.07))
            .flex()
            .items_center()
            .gap(px(2.))
            .child(self.overview_controls(true, window, cx))
            .child(
                div()
                    .id("original-hide-bot-overview")
                    .debug_selector(|| "original-hide-bot-overview".into())
                    .role(Role::Button)
                    .aria_label("Hide overview")
                    .aria_toggled(gpui::Toggled::True)
                    .size(px(24.))
                    .flex_shrink_0()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(content(1.))
                    .hover(|s| s.bg(content(0.1)))
                    .child(icon("sidebar-right", 14.).text_color(content(1.)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let owner = owner.clone();
                        cx.spawn(async move |_, cx| {
                            let _ = owner.update_in(cx, |shell, window, cx| {
                                shell.close_bot_overview(window, cx)
                            });
                        })
                        .detach();
                    })),
            )
            .into_any_element()
    }
    pub(crate) fn overview_controls(
        &self,
        expand_label: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(bot) = self.current() else {
            return div().into_any_element();
        };
        let progress = self
            .overview_reveal
            .as_ref()
            .and_then(|r| r.progress(self.overview_tab, window, cx));
        let browser_available = self
            .current()
            .is_some_and(|bot| self.browser_enabled_for(bot));
        let tabs = [
            (OverviewTab::Overview, "Overview", "dashboard", 0),
            (
                OverviewTab::Sessions,
                "Sub-agents",
                "message-multiple",
                bot.launches.len(),
            ),
            (
                OverviewTab::Documents,
                "Documents",
                "file",
                bot.documents.len(),
            ),
            (OverviewTab::Habits, "Habits", "clock", self.habits.len()),
            (
                OverviewTab::Changes,
                "Changes",
                "file-diff",
                self.project_changes.count(&bot.id),
            ),
        ];
        div()
            .id("bot-overview-tabs")
            .debug_selector(|| "bot-overview-tabs".into())
            .role(Role::TabList)
            .aria_label("Bot details")
            .h(px(TITLE_BAR_HEIGHT))
            .flex_1()
            .min_w_0()
            .mr(px(2.))
            .flex()
            .items_center()
            .gap(px(2.))
            .children(tabs.into_iter().map(|(tab, label, glyph, count)| {
                let selected = self.overview_tab == tab;
                let unfolded = match progress {
                    Some((_, p)) if selected => p,
                    Some((closing, p)) if tab == closing => 1. - p,
                    _ if selected => 1.,
                    _ => 0.,
                };
                let id = match tab {
                    OverviewTab::Overview => "bot-overview-Overview",
                    OverviewTab::Sessions => "bot-overview-Sessions",
                    OverviewTab::Documents => "bot-overview-Documents",
                    OverviewTab::Habits => "bot-overview-Habits",
                    OverviewTab::Changes => "bot-overview-Changes",
                    OverviewTab::Browser => "bot-overview-Browser",
                };
                crate::project_tabs::tab_button(
                    id,
                    (label, count),
                    glyph,
                    selected,
                    tab == OverviewTab::Changes && count > 0 && !selected,
                    if expand_label { unfolded } else { 0. },
                    window,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.select_overview(tab, cx)))
            }))
            .child(crate::shell::titlebar_drag_area().flex_1().min_w_0())
            .when(browser_available, |d| {
                d.child(
                    icon_button("bot-browser", "Open Browser", "globe")
                        .debug_selector(|| "bot-overview-Browser".into())
                        .aria_label("Open Browser")
                        .when(self.overview_tab == OverviewTab::Browser, |d| {
                            d.bg(content(0.1))
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_overview(OverviewTab::Browser, cx)
                        })),
                )
            })
            .when(self.overview_tab == OverviewTab::Habits, |d| {
                d.child(
                    icon_button("bot-new-habit", "New habit", "plus")
                        .debug_selector(|| "bot-new-habit".into())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.route = Some(Route::NewHabit);
                            this.clear_habit_fields();
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }
    pub(super) fn overview_panel(
        &mut self,
        bot: &Bot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let browser_available = self.browser_enabled_for(bot);
        if self.overview_tab == OverviewTab::Browser && !browser_available {
            self.overview_tab = OverviewTab::Overview;
        }
        if self.overview_tab != OverviewTab::Browser
            && let Some(view) = &self.browser_view
        {
            let view = view.clone();
            view.update(cx, |view, cx| view.set_visible(false, cx));
        }
        self.ensure_changes_summary(bot, cx);
        if self.overview_tab == OverviewTab::Changes {
            self.ensure_changes(bot, window, cx);
        } else {
            self.pause_changes(cx);
        }
        let body = match self.overview_tab {
            OverviewTab::Overview => self.dashboard(bot, window, cx),
            OverviewTab::Sessions => self.session_list(bot, cx),
            OverviewTab::Habits => self.habits_list(bot, cx),
            OverviewTab::Documents => self.document_list(bot, cx),
            OverviewTab::Changes => self.changes_list(bot, cx),
            OverviewTab::Browser => {
                let view = if let Some(view) = &self.browser_view {
                    view.clone()
                } else {
                    let service = self.browser_service.clone();
                    let view = cx.new(|cx| crate::browser::BrowserView::new(service, window, cx));
                    self.observations.push(cx.subscribe_in(
                        &view,
                        window,
                        |this, _, event: &crate::browser::BrowserEvent, window, cx| match event {
                            crate::browser::BrowserEvent::SendAnnotation { path, prompt } => {
                                if let Some(chat) = this.chat() {
                                    chat.update(cx, |chat, cx| {
                                        chat.attach_browser_annotation(
                                            path.clone(),
                                            prompt.clone(),
                                            cx,
                                        )
                                    });
                                }
                            }
                            crate::browser::BrowserEvent::OpenFloating => {
                                let owner = this.owner.clone();
                                window.defer(cx, move |window, cx| {
                                    let _ = owner.update(cx, |shell, cx| {
                                        shell.open_browser_floating_from_bot(window, cx)
                                    });
                                });
                            }
                        },
                    ));
                    self.browser_view = Some(view.clone());
                    view
                };
                // UI tests render the shared surface without launching a real
                // headless Chromium engine on the test scheduler.
                if !cx.is_test() {
                    view.update(cx, |view, cx| view.set_visible(true, cx));
                }
                view.cached(gpui::StyleRefinement::default().flex_1().min_h_0().w_full())
                    .into_any_element()
            }
        };
        div()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(body)
            .into_any_element()
    }
    fn session_list(&mut self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let filter = self.field(
            "bot-session-search",
            "Search sub-agents…",
            String::new(),
            false,
            cx,
        );
        let query = filter.read(cx).content.to_lowercase();
        let views = self
            .owner
            .upgrade()
            .map(|owner| owner.read(cx).bot_session_views(cx))
            .unwrap_or_default();
        let mut launches: Vec<_> = bot
            .launches
            .iter()
            .rev()
            .filter(|l| {
                self.session_filters
                    .matches(l, views.iter().find(|v| v.id == l.session_id))
                    && format!(
                        "{} {} {}",
                        views
                            .iter()
                            .find(|v| v.id == l.session_id)
                            .map(|v| v.title.as_str())
                            .unwrap_or(&l.title),
                        views
                            .iter()
                            .find(|v| v.id == l.session_id)
                            .map(|v| v.cwd.as_str())
                            .unwrap_or(&l.cwd),
                        l.harness
                    )
                    .to_lowercase()
                    .contains(&query)
            })
            .cloned()
            .collect();
        // Most recent activity first: running or waiting sessions, then by
        // last update. Launch order alone puts re-attached old sessions on top.
        launches.sort_by_cached_key(|l| {
            std::cmp::Reverse(
                views
                    .iter()
                    .find(|v| v.id == l.session_id)
                    .map(|v| (v.busy || v.needs_input, v.updated_at)),
            )
        });
        let search_bar = search_bar(filter).child(
            icon_button("bot-session-filter", "Filter sub-agents", "filter")
                .relative()
                .child(self.session_filter_anchor.probe())
                .on_click(cx.listener(|this, _, window, cx| this.filter_menu(window, cx))),
        );
        let no_matches = launches.is_empty() && !bot.launches.is_empty();
        div().size_full().flex().flex_col()
            .when(!bot.launches.is_empty(),|d|d.child(search_bar))
            .child(div().id("bot-session-list").debug_selector(|| "bot-session-list".into()).flex_1().min_h_0().overflow_y_scroll().p_2().flex().flex_col().gap_1p5()
                .when(bot.launches.is_empty(),|d|d.child(empty_state("message-multiple",&format!("Ask {} to hand work to a sub-agent on one of your projects, like a bug fix or a review, and it shows up here.",bot.label()))))
                .when(no_matches,|d|d.child(empty_state("search-01",if query.trim().is_empty(){"No sub-agents match these filters."}else{"No sub-agents match this search."})))
                .children(launches.into_iter().map(|launch|{
                    let id = launch.session_id;
                    let state = views.iter().find(|v| v.id == id);
                    let title = state.map(|s| s.title.clone()).unwrap_or(launch.title.clone());
                    let cwd = state.map(|s| &s.cwd).unwrap_or(&launch.cwd);
                    let project = bot.projects.iter().find(|p| native_code_core::files::path_key(p) == native_code_core::files::path_key(cwd)).unwrap_or(cwd);
                    let project = std::path::Path::new(project).file_name().map_or(project.clone(), |n| n.to_string_lossy().to_string());
                    let branch = state.and_then(|s| s.branch.clone());
                    sub_agent_card(SubAgent {
                        id,
                        title,
                        harness: &launch.harness,
                        model: state.map(|s| s.model.clone()).filter(|m| !m.is_empty()),
                        model_id: launch.model.as_deref(),
                        place: match &branch { Some(b) => format!("{project} · {b}"), None => project },
                        branch: branch.is_some(),
                        state: match state {
                            Some(s) if s.needs_input => AgentState::NeedsInput,
                            Some(s) if s.busy => AgentState::Working,
                            Some(s) => AgentState::Idle(s.updated_at),
                            None => AgentState::Unavailable,
                        },
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.route = Some(Route::Session(id));
                        cx.notify();
                    }))
}))).into_any_element()
    }
    fn document_list(&mut self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let filter = self.field(
            "bot-document-search",
            "Search documents…",
            String::new(),
            false,
            cx,
        );
        let query = filter.read(cx).content.to_string();
        let documents: Vec<_> = bot
            .documents
            .iter()
            .rev()
            .filter(|d| matches_query(&query, &format!("{} {}", d.title, d.summary)))
            .collect();
        let list = div()
            .id("bot-document-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .flex()
            .flex_col()
            .gap_1p5()
            .when(bot.documents.is_empty(), |d| {
                d.child(empty_state(
                    "file",
                    &format!(
                        "Ask {} to write something up, like a plan or a summary, and it shows up here.",
                        bot.label()
                    ),
                ))
            })
            .when(documents.is_empty() && !bot.documents.is_empty(), |d| {
                d.child(empty_state("search-01", "No documents match this search."))
            })
            .children(documents.into_iter().map(|document| {
                // BotOverview's DocumentRow: laid out like a habit.
                let id = document.id.clone();
                let visual = matches!(document.kind.as_str(), "html" | "visual");
                let label = if visual { "Visual" } else { "Document" };
                outlined(div().id(SharedString::from(format!("bot-document-{id}"))))
                    .debug_selector({
                        let id = id.clone();
                        move || format!("bot-document-{id}")
                    })
                    .role(Role::Button)
                    .aria_label(format!("Open {} {}", label.to_lowercase(), document.title))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .flex_shrink_0()
                    .px(px(10.))
                    .py_2()
                    .child(
                        div()
                            .size(px(28.))
                            .flex_shrink_0()
                            .rounded_md()
                            .bg(content(0.06))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                icon(if visual { "chart-square" } else { "file" }, 14.)
                                .text_color(content(0.6)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .line_height(px(20.))
                                    .text_color(content(0.85))
                                    .child(document.title.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .text_color(content(0.4))
                                    .child(if document.summary.trim().is_empty() {
                                        label.to_string()
                                    } else {
                                        document.summary.clone()
                                    }),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_document(&id, cx);
                        this.route = Some(Route::Document(id.clone()));
                        cx.notify();
                    }))
            }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(!bot.documents.is_empty(), |d| d.child(search_bar(filter)))
            .child(list)
            .into_any_element()
    }
    pub(super) fn page_header(&self, title: &str, cx: &mut Context<Self>) -> Div {
        div()
            .h(px(40.))
            .flex_shrink_0()
            .min_w_0()
            .overflow_hidden()
            .border_b_1()
            .border_color(content(0.1))
            .px_2()
            .flex()
            .items_center()
            .gap_2()
            .child(
                icon_button("bot-page-back", "Back", "chevron-left")
                    .debug_selector(|| "bot-page-back".into())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.route = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.to_string()),
            )
    }
    pub(super) fn route_page(
        &mut self,
        bot: &Bot,
        route: Route,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let interactive = self.route.as_ref() == Some(&route);
        match route {
            Route::Review => div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.page_header("Changes", cx))
                .when_some(self.review.clone(), |d, review| {
                    d.child(div().flex_1().min_h_0().child(review))
                })
                .into_any_element(),
            Route::Session(id) => {
                let view = self.owner.upgrade().and_then(|owner| {
                    owner.update(cx, |owner, cx| owner.bot_ensure_session(id, cx))
                });
                if let Some(view) = &view {
                    view.update(cx, |v, cx| v.load(cx));
                }
                let title = view
                    .as_ref()
                    .map(|v| v.read(cx).summary.title.clone())
                    .unwrap_or_else(|| "Session unavailable".into());
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        self.page_header(&title, cx).child(
                            icon_button(
                                "bot-open-session",
                                "Open session in workspace",
                                "external-link",
                            )
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.open_workspace(id, w, cx)),
                            ),
                        ),
                    )
                    .when_some(view, |d, view| {
                        d.child(div().flex_1().min_h_0().child(view))
                    })
                    .into_any_element()
            }
            Route::Document(id) => {
                let Some(document) = self
                    .work
                    .documents
                    .get(&id)
                    .or_else(|| {
                        bot.documents.iter().find(|d| {
                            d.id == id
                                && (d.kind == "visual" || !bot.desktop_document_ids.contains(&id))
                        })
                    })
                    .cloned()
                else {
                    let title = bot
                        .documents
                        .iter()
                        .find(|d| d.id == id)
                        .map_or("Document", |d| d.title.as_str());
                    return div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .child(self.page_header(title, cx))
                        .child(empty(if self.work.loading_documents.contains(&id) {
                            "Loading document…"
                        } else {
                            "Document unavailable"
                        }))
                        .into_any_element();
                };
                let view: AnyElement = if document.kind == "html"
                    && (self.settings.is_some()
                        || self.menu.is_some()
                        || self.picker.is_some()
                        || self.background.is_some())
                {
                    div().into_any_element()
                } else if document.kind == "html" {
                    let html = self
                        .html_documents
                        .entry(id.clone())
                        .or_insert_with(|| {
                            cx.new(|_| super::html::Html::new(document.body.clone()))
                        })
                        .clone();
                    html.update(cx, |html, _| html.set_interactive(interactive));
                    html.into_any_element()
                } else if document.kind == "visual" {
                    // The same native dither visual the chat shows, on its own page.
                    let visual = match self.visual_documents.get(&id) {
                        Some(view) => Some(view.clone()),
                        None => serde_json::from_str(&document.body).ok().map(|visual| {
                            // The page header already titles it.
                            let view = cx.new(|cx| {
                                let mut view = crate::visuals::VisualView::new(visual, cx);
                                view.set_inline(Some(String::new()), cx);
                                view
                            });
                            self.visual_documents.insert(id.clone(), view.clone());
                            view
                        }),
                    };
                    match visual {
                        Some(view) => div()
                            .id("bot-visual-document")
                            .size_full()
                            .overflow_y_scroll()
                            .px_4()
                            .py_3()
                            .child(view)
                            .into_any_element(),
                        None => empty("Visual unavailable"),
                    }
                } else {
                    self.documents
                        .entry(id.clone())
                        .or_insert_with(|| {
                            cx.new(|cx| {
                                crate::transcript::TranscriptView::document(
                                    document.body.clone(),
                                    cx,
                                )
                            })
                        })
                        .clone()
                        .into_any_element()
                };
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.page_header(&document.title, cx).when(
                        document.kind != "visual",
                        |header| {
                            header.child(
                                icon_button("bot-document-copy", "Copy document", "response-copy")
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            document.body.clone(),
                                        ))
                                    }),
                            )
                        },
                    ))
                    .child(div().flex_1().min_h_0().child(view))
                    .into_any_element()
            }
            Route::Habit(id) => self.habit_page(bot, Some(&id), window, cx),
            Route::NewHabit => self.habit_page(bot, None, window, cx),
        }
    }
    pub(super) fn settings_modal(
        &mut self,
        bot: &Bot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Some(section) = self.settings else {
            // The next visit starts at the top.
            self.settings_scroll = Default::default();
            return None;
        };
        if self.settings_to_workplace {
            // The page has to be laid out once before it can scroll to a child.
            if self.settings_scroll.bounds().size.height > px(0.) {
                self.settings_to_workplace = false;
                self.settings_scroll
                    .scroll_to_top_of_item(if bot.machine.is_some() {
                        RUNS_ON_HEADING
                    } else {
                        WORKPLACE_HEADING
                    });
            } else {
                let this = cx.entity();
                window.defer(cx, move |_, cx| this.update(cx, |_, cx| cx.notify()));
            }
        }
        let size = window.viewport_size();
        let width = 880f32.min(size.width.as_f32() - 24.);
        let height = 680f32.min(size.height.as_f32() - 32.);
        let body = match section {
            SettingsSection::General => self.general_settings(bot, window, cx),
            SettingsSection::Soul => self.soul_page(bot, cx),
            SettingsSection::Memory => self.memory_page(bot, window, cx),
            SettingsSection::Skills => self.skills_settings_page(bot, cx),
        };
        self.bind_settings_blurs(window, cx);
        let weak = cx.weak_entity();
        Some(
            div()
                .absolute()
                .size_full()
                .child(
                    gpui::deferred(
                        gpui::anchored()
                            .position(gpui::point(px(0.), px(0.)))
                            .child(
                                div()
                                    .w(size.width)
                                    .h(size.height)
                                    .bg(gpui::black().opacity(0.4))
                                    .occlude(),
                            ),
                    )
                    .with_priority(69),
                )
                .child(
                    popover(
                        "bot-settings-modal",
                        Anchor::Point(gpui::point(
                            px((size.width.as_f32() - width) / 2.),
                            px((size.height.as_f32() - height) / 2.),
                        )),
                    )
                    .ignore(self.notice_region.clone())
                    .modal_surface(true)
                    .without_animation()
                    .priority(70)
                    .width(width)
                    .height(height)
                    .gap(0.)
                    .on_dismiss(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.save_open_file(cx);
                            this.settings = None;
                            this.picker = None;
                            cx.notify();
                        });
                    })
                    .child(
                        div()
                            .id("bot-settings-dialog")
                            .debug_selector(|| "bot-settings-dialog".into())
                            .role(Role::Dialog)
                            .track_focus(&self.settings_focus)
                            .aria_label(format!("{} settings", bot.label()))
                            .h_full()
                            .w_full()
                            .flex()
                            .relative()
                            .child(
                                div()
                                    .id("bot-settings-navigation")
                                    .debug_selector(|| "bot-settings-navigation".into())
                                    .role(Role::Navigation)
                                    .aria_label("Settings sections")
                                    .w(px(192.))
                                    .flex_shrink_0()
                                    .h_full()
                                    .border_r_1()
                                    .border_color(content(0.04))
                                    .p_2()
                                    .flex()
                                    .flex_col()
                                    .gap_px()
                                    .child(
                                        div()
                                            .px_2p5()
                                            .pt_1p5()
                                            .pb_2()
                                            .text_size(px(11.))
                                            .text_color(content(0.45))
                                            .child("Settings"),
                                    )
                                    .children(
                                        [
                                            (SettingsSection::General, "General", "settings"),
                                            (SettingsSection::Soul, "Soul", "sparkles"),
                                            (SettingsSection::Memory, "Memory", "sticky-note"),
                                            (SettingsSection::Skills, "Skills", "sparkles"),
                                        ]
                                        .into_iter()
                                        .map(
                                            |(tab, label, glyph)| {
                                                let row_id = format!("bot-settings-{label}");
                                                div()
                                                    .id(SharedString::from(row_id.clone()))
                                                    .debug_selector(move || row_id.clone())
                                                    .role(Role::Button)
                                                    .aria_label(label)
                                                    .w_full()
                                                    .h(px(32.))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .flex_row()
                                                    .items_center()
                                                    .justify_start()
                                                    .text_align(gpui::TextAlign::Left)
                                                    .gap(px(10.))
                                                    .px(px(10.))
                                                    .py(px(6.))
                                                    .rounded_lg()
                                                    .text_size(px(13.))
                                                    .line_height(px(20.))
                                                    .text_color(content(if section == tab {
                                                        1.
                                                    } else {
                                                        0.65
                                                    }))
                                                    .when(section == tab, |d| d.bg(content(0.08)))
                                                    .when(section != tab, |d| {
                                                        d.hover(|d| {
                                                            d.bg(content(0.05))
                                                                .text_color(content(1.))
                                                        })
                                                    })
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "bot-settings-icon-{label}"
                                                            )))
                                                            .debug_selector(move || {
                                                                format!("bot-settings-icon-{label}")
                                                            })
                                                            .size(px(14.))
                                                            .flex_shrink_0()
                                                            .child(icon(glyph, 14.).text_color(
                                                                content(if section == tab {
                                                                    1.
                                                                } else {
                                                                    0.65
                                                                }),
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "bot-settings-label-{label}"
                                                            )))
                                                            .debug_selector(move || {
                                                                format!(
                                                                    "bot-settings-label-{label}"
                                                                )
                                                            })
                                                            .child(label),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.save_open_file(cx);
                                                            if tab == SettingsSection::Skills {
                                                                this.refresh_skill_library();
                                                            }
                                                            this.settings = Some(tab);
                                                            window.focus(&this.settings_focus, cx);
                                                            cx.notify();
                                                        },
                                                    ))
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .flex()
                                    .flex_col()
                                    .child(body),
                            )
                            .child(
                                div().absolute().right_3().top_1p5().child(
                                    icon_button(
                                        "bot-settings-close",
                                        "Close Bot settings",
                                        "close",
                                    )
                                    .size(px(28.))
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.save_open_file(cx);
                                            this.settings = None;
                                            cx.notify();
                                        },
                                    )),
                                ),
                            ),
                    ),
                )
                .into_any_element(),
        )
    }
    fn general_settings(
        &mut self,
        bot: &Bot,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = self.field("bot-name", "Name", bot.name.clone(), false, cx);
        name.update(cx, |f, cx| {
            f.set_font_size(15.);
            f.set_line_height(20.);
            f.set_centered(true);
            f.set_placeholder(bot.label(), cx);
        });
        let look = bot.id.clone();
        let add = bot.id.clone();
        let reset = bot.id.clone();
        let chat = self.chat();
        let model = chat
            .as_ref()
            .map(|v| v.read(cx).bot_model_label())
            .unwrap_or_else(|| "Loading…".into());
        let provider = chat
            .as_ref()
            .map(|v| v.read(cx).summary.provider.clone())
            .unwrap_or_else(|| "codex".into());
        let mode = chat
            .as_ref()
            .map(|v| v.read(cx).settings.access)
            .unwrap_or(AccessMode::Auto);
        let model_options = chat
            .as_ref()
            .map(|v| v.read(cx).bot_model_options())
            .unwrap_or_default();
        let sub = self.subsession_choice(bot, cx);
        let fallback = bot.fallback.clone();
        let fallback_kind = fallback
            .as_ref()
            .and_then(|target| Kind::parse(&target.harness))
            .unwrap_or_else(|| Kind::from_id(&provider));
        let fallback_project = chat
            .as_ref()
            .map(|v| v.read(cx).summary.cwd.clone())
            .unwrap_or_default();
        let fallback_profile = if fallback
            .as_ref()
            .is_some_and(|target| target.harness == provider)
        {
            chat.as_ref()
                .map(|v| v.read(cx).settings.account.clone())
                .unwrap_or_default()
        } else {
            crate::accounts::get(cx)
                .map(|center| center.read(cx).selected(fallback_kind, &fallback_project))
                .unwrap_or_default()
        };
        let fallback_model_label: SharedString = fallback
            .as_ref()
            .map(|target| {
                let name = crate::pickers::cached_model_name(fallback_kind, Some(&target.model));
                format!("{} · {name}", fallback_kind.label()).into()
            })
            .unwrap_or_else(|| "Off".into());
        let fallback_efforts = fallback
            .as_ref()
            .and_then(|target| {
                native_code_core::catalog::cached_models_for(fallback_kind, &fallback_profile)?
                    .into_iter()
                    .find(|model| model.id == target.model)
                    .map(|model| {
                        native_code_core::app_access::effort_choices(fallback_kind, &model)
                    })
            })
            .unwrap_or_default();
        let fallback_effort_label: SharedString =
            match fallback.as_ref().and_then(|target| target.effort.clone()) {
                Some(effort) => crate::conversation::effort_name(&effort).into(),
                None if fallback.is_some() => "Model default".into(),
                None => "Off".into(),
            };
        let access_icon = match mode {
            AccessMode::FullAccess => "shield-alert",
            AccessMode::Auto => "sparkles",
            AccessMode::AutoAcceptEdits => "pencil-edit",
            _ => "square-lock",
        };
        let plain = |id, label: SharedString| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label.clone())
                .h(px(28.))
                .px_1p5()
                .mx(px(-6.))
                .rounded_md()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.))
                .text_color(content(0.85))
                .hover(|s| s.bg(content(0.06)))
                .child(label)
        };
        div().id("bot-general-settings").debug_selector(||"bot-general-settings".into())
            .flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.settings_scroll).px_8().pt_6().pb_8()
            .child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child("General"))
            .child(div().flex().flex_col().items_center().pt_4().pb_6()
                .child(div().id("bot-look").debug_selector(||"bot-look".into()).role(Role::Button)
                    .aria_label("Change avatar and color").relative().size(px(80.)).flex_shrink_0()
                    .flex().items_center().justify_center().rounded_2xl().border_1().border_color(content(0.04))
                    .bg(content(0.04)).hover(|s|s.bg(content(0.08)))
                    .child(self.settings_anchor.probe())
                    .child(avatar::avatar(&bot.mascot, bot.color, "idle", 48., false))
                    .on_click(cx.listener(move |this, _, w, cx|this.open_settings_look(&look,w,cx))))
                .child(div().id("bot-name-field").debug_selector(||"bot-name-field".into()).mt_3().h(px(32.)).w(px(256.)).max_w_full().px_2().py_1p5()
                    .rounded_md().font_weight(FontWeight::MEDIUM).hover(|s|s.bg(content(0.05))).child(name)))
            .child(heading("Model", None))
            .child(card()
                .child(setting("Model",Some("What it thinks and replies with."),
                    div().id("bot-settings-model").role(Role::Button).aria_label(format!("Choose model, {model}"))
                        .h(px(28.)).px_1p5().mx(px(-6.)).rounded_md().flex().items_center().gap_2()
                        .text_size(px(12.)).text_color(content(0.85)).hover(|s|s.bg(content(0.06)))
                        .child(self.model_anchor.probe()).child(provider_icon(&provider,14.)).child(model)
                        .on_click(cx.listener(|this,_,w,cx|this.open_model_picker(w,cx))).into_any_element()))
                .children(model_options.into_iter().filter_map(|item| {
                    let MenuItem::Action(option)=item else { return None; };
                    let label=option.label.clone();
                    let value=option.value.clone().unwrap_or_else(||if option.checked {"On"}else{"Off"}.into());
                    let anchor=AnchorSlot::default(); let probe=anchor.probe();
                    Some(setting(&label,None,
                        plain(SharedString::from(format!("bot-option-{}",option.id)),value).child(probe)
                            .on_click(cx.listener(move |this,_,w,cx| {
                                if option.submenu.is_empty() {
                                    if let Some(chat)=this.chat() && let Err(e)=chat.update(cx,|v,cx|v.bot_pick_model_option(&option.id,cx)) { this.error=Some(e); }
                                    this.changed(cx);
                                } else { this.open_model_option(option.label.clone(),option.submenu.clone(),anchor.clone(),w,cx); }
                            })).into_any_element()).border_t_1().border_color(content(0.04)))
                }))
                .child(setting("Fallback on quota limit",Some("Retry once with this model when this Bot's turns run out of quota."),
                    div().id("bot-fallback-model").debug_selector(||"bot-fallback-model".into()).role(Role::Button)
                        .aria_label(format!("Fallback on quota limit, {fallback_model_label}"))
                        .h(px(28.)).px_1p5().mx(px(-6.)).rounded_md().flex().items_center().gap_2()
                        .text_size(px(12.)).text_color(content(0.85)).hover(|s|s.bg(content(0.06)))
                        .child(self.fallback_model_anchor.probe())
                        .when(fallback.is_some(),|d|d.child(provider_icon(fallback_kind.id(),14.)))
                        .child(fallback_model_label)
                        .on_click(cx.listener(|this,_,w,cx|this.open_fallback_model_picker(w,cx))).into_any_element())
                    .border_t_1().border_color(content(0.04)))
                .when(fallback.is_some() && !fallback_efforts.is_empty(),|d|d.child(setting("Fallback effort",None,
                    plain(SharedString::from("bot-fallback-effort"),fallback_effort_label).child(self.fallback_effort_anchor.probe())
                        .on_click(cx.listener(|this,_,w,cx|this.open_fallback_effort_picker(w,cx))).into_any_element())
                    .border_t_1().border_color(content(0.04))))
                .child(setting("Permissions",Some("What it may do without asking."),
                    div().id("bot-settings-access").role(Role::Button).aria_label(format!("Permissions, {}",mode.label()))
                        .h(px(28.)).max_w(px(208.)).px_1p5().mx(px(-6.)).rounded_md().flex().items_center().gap_2()
                        .text_size(px(12.)).text_color(content(0.85)).hover(|s|s.bg(content(0.06)))
                        .child(self.access_anchor.probe()).child(icon(access_icon,14.).when(mode==AccessMode::FullAccess,|i|i.text_color(rgb(0xffb900))))
                        .child(mode.label()).child(icon("chevron-down",12.))
                        .on_click(cx.listener(|this,_,w,cx|this.open_access_picker(w,cx))).into_any_element())
                    .border_t_1().border_color(content(0.04))))
            .child(heading("Runs on",Some("The computer it lives on. Move it when it is idle: its soul, memory and habits come along.")))
            .child(self.runs_on_card(bot,cx))
            .when(bot.machine.is_none(),|d|d
                .child(heading(&format!("Where {} works",bot.label()),Some("The screen it uses when a task needs one. Its chats and project files stay where they are.")))
                .child(self.workplace_card(bot,cx)))
            .child(heading("Projects",Some("It can see every session, note and folder in these.")))
            .child(card()
                .children(bot.projects.iter().enumerate().map(|(ix,project)| {
                    let remove=project.clone();
                    let appearance=self.owner.upgrade().and_then(|o|o.read(cx).workspace.project_appearance.get(project).cloned()).unwrap_or_default();
                    let label=appearance.label(project);
                    let place=machine::project_place(project,cx);
                    let out_of_reach=!bot.reaches(project);
                    let pretty=if let Some((name,path))=&place {format!("{name} · {path}")} else if out_of_reach {format!("This computer · {project}")} else {std::env::var("HOME").ok().and_then(|home|project.strip_prefix(&home).map(|rest|format!("~{rest}"))).unwrap_or_else(||project.clone())};
                    let group:SharedString=format!("bot-project-{ix}").into();
                    div().id(("bot-project",ix)).group(group.clone()).min_h(px(48.)).flex().items_center().gap_3().px_3().py_2()
                        .when(ix>0,|d|d.border_t_1().border_color(content(0.04)))
                        .child(div().size(px(32.)).flex_shrink_0().rounded_lg().bg(content(0.05)).flex().items_center().justify_center()
                            .child(crate::project_settings::project_icon(&appearance,project,16.)))
                        .child(div().flex_1().min_w_0().when(out_of_reach,|d|d.opacity(0.5))
                            .child(div().text_size(px(13.)).line_height(px(20.)).text_color(content(0.9)).truncate().child(label))
                            .child(div().text_size(px(11.)).line_height(px(16.)).text_color(content(0.4)).truncate().child(pretty)))
                        .child(icon_button("bot-remove-project","Remove project","close").opacity(0.).group_hover(group,|s|s.opacity(1.))
                            .on_click(cx.listener(move |this,_,_,cx| { if let Some(id)=this.active.clone() {
                                if let Some(m)=this.roster.get_mut(&id) {m.projects.retain(|p|p!=&remove);}
                                this.configure_chat(&id,cx);this.save(cx);
                            }})))
                }))
                .child(div().id("bot-add-project").role(Role::Button).aria_label("Add project").h(px(44.)).px_3().flex().items_center().gap_3()
                    .text_size(px(13.)).text_color(content(0.55)).hover(|s|s.bg(content(0.04)).text_color(content(1.)))
                    .when(!bot.projects.is_empty(),|d|d.border_t_1().border_color(content(0.04)))
                    .child(self.projects_anchor.probe())
                    .child(div().size(px(32.)).rounded_lg().border_1().border_color(content(0.15)).flex().items_center().justify_center().child(icon("plus",14.)))
                    .child("Add project").on_click(cx.listener(move |this,_,w,cx|this.pick_project(&add,w,cx)))))
            .child(heading("Sessions it starts",None))
            .child(card()
                .child(switch_setting("Show sessions in sidebar","Sessions it starts appear in your project sidebar. Hidden ones stay saved and open from its overview.",false,
                    self.switch("bot-show-started",bot.show_started_sessions_in_sidebar,false,|m,on|m.show_started_sessions_in_sidebar=on,cx)))
                .child(switch_setting("Group in a folder",&format!("Sessions it starts go in a “{}” folder in your project sidebar.",bot.label()),!bot.show_started_sessions_in_sidebar,
                    self.switch("bot-group-started",bot.show_started_sessions_in_sidebar&&bot.use_sidebar_folders,!bot.show_started_sessions_in_sidebar,|m,on|m.use_sidebar_folders=on,cx))
                    .border_t_1().border_color(content(0.04)))
                .child(setting("Model",Some("For sessions it starts without naming one."),
                    div().id("bot-subsession-model").role(Role::Button).aria_label(format!("Model for sessions it starts, {}",sub.model_label))
                        .h(px(28.)).px_1p5().mx(px(-6.)).rounded_md().flex().items_center().gap_2()
                        .text_size(px(12.)).text_color(content(0.85)).hover(|s|s.bg(content(0.06)))
                        .child(self.subsession_model_anchor.probe())
                        .when_some(sub.provider,|d,kind|d.child(provider_icon(&kind,14.))).child(sub.model_label.clone())
                        .on_click(cx.listener(|this,_,w,cx|this.open_subsession_model_picker(w,cx))).into_any_element())
                    .border_t_1().border_color(content(0.04)))
                .when(!sub.efforts.is_empty(),|d|d.child(setting("Effort",None,
                    plain(SharedString::from("bot-subsession-effort"),sub.effort_label.clone()).child(self.subsession_effort_anchor.probe())
                        .on_click(cx.listener(|this,_,w,cx|this.open_subsession_effort_picker(w,cx))).into_any_element())
                    .border_t_1().border_color(content(0.04))))
                .child(setting("Concurrent sub-agents",Some("How many background sessions it may have running at once. New starts are refused with an actionable error until one finishes."),self.active_limit_choices(bot,cx))
                    .border_t_1().border_color(content(0.04))))
            .child(heading("Tools",Some("What this Bot can use in its turns. Inherit follows your global setting; Bot overrides apply to every session it starts.")))
            .child(card().child(self.bot_tool_controls(bot,cx)))
            .child(heading("Heartbeat",Some("When it has been quiet for a while, it looks over its recent work, sessions you left, your notes and inbox, and suggests what to do next. It never acts without asking.")))
            .child(card()
                .child(switch_setting("Check in on its own","Quiet check-ins leave nothing behind; you only hear from it when it has an idea.",false,
                    self.switch("bot-heartbeat",bot.heartbeat_minutes>0,false,|m,on|m.heartbeat_minutes=if on {heartbeat::DEFAULT_MINUTES} else {0},cx)))
                .child(setting("After it has been quiet for",None,self.heartbeat_intervals(bot,cx))
                    .when(bot.heartbeat_minutes==0,|d|d.opacity(0.4)).border_t_1().border_color(content(0.04))))
            .child(heading("Chat narration",Some("What it tells you while it works, and when you haven't asked. Writing to you outside a chat is set in Settings → Proactivity.")))
            .child(self.messaging_settings(bot,cx))
            .child(heading("Conversation",None))
            .child(card().child(setting("Reset conversation",Some("Clear all messages and start fresh. Its soul, memory and habits stay."),
                div().id("bot-reset").role(Role::Button).aria_label("Reset").flex().items_center().px_3().py_1p5().rounded_md().text_size(px(12.)).border_1().border_color(content(0.04)).text_color(rgb(0xff6467)).hover(|s|s.bg(rgb(0xfb2c36).opacity(0.1))).child("Reset")
                    .on_click(cx.listener(move |this,_,w,cx|this.reset_conversation(&reset,w,cx))).into_any_element())))
            .into_any_element()
    }
    fn active_limit_choices(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let mut choices = vec![2u32, 4, 6, 10];
        if !choices.contains(&bot.max_active_sessions) {
            choices.push(bot.max_active_sessions);
            choices.sort_unstable();
        }
        div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap_1()
            .children(choices.into_iter().map(|limit| {
                let selected = bot.max_active_sessions == limit;
                div()
                    .id(("bot-active-limit", limit as usize))
                    .debug_selector(move || format!("bot-active-limit-{limit}"))
                    .role(Role::Button)
                    .aria_label(format!("Up to {limit} concurrent sub-agents"))
                    .aria_selected(selected)
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .text_size(px(12.))
                    .border_1()
                    .border_color(content(if selected { 0.2 } else { 0.06 }))
                    .when(selected, |d| d.bg(content(0.08)).text_color(content(1.)))
                    .when(!selected, |d| d.text_color(content(0.55)))
                    .hover(|s| s.bg(content(0.05)))
                    .child(limit.to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(id) = this.active.clone()
                            && let Some(m) = this.roster.get_mut(&id)
                        {
                            m.max_active_sessions = limit;
                            this.save(cx);
                            cx.notify();
                        }
                    }))
            }))
            .into_any_element()
    }
    fn bot_tool_controls(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let effective = crate::runtime::read_store(&self.store)
            .lock()
            .map(|store| store.resolve_bot_capabilities(bot))
            .unwrap_or_else(|_| {
                native_code_core::capabilities::resolve(
                    native_code_core::capabilities::global(),
                    Default::default(),
                    Some(bot.capabilities),
                )
            });
        div()
            .children(
                native_code_core::capabilities::Capability::ALL.map(|capability| {
                    let current = bot.capabilities.get(capability);
                    let state = if effective.get(capability) {
                        "On"
                    } else {
                        "Off"
                    };
                    let description = format!(
                        "Currently {state}, from your {} setting.",
                        effective.source(capability).label()
                    );
                    let bot_id = bot.id.clone();
                    setting(
                        capability.label(),
                        Some(description.as_str()),
                        div()
                            .flex()
                            .gap_1()
                            .children(native_code_core::capabilities::CapabilityOverride::ALL.map(
                                |value| {
                                    let selected = current == value;
                                    div()
                                        .id(SharedString::from(format!(
                                            "bot-tool-{}-{}",
                                            capability.id(),
                                            value.id()
                                        )))
                                        .debug_selector({
                                            let capability = capability.id();
                                            let id = value.id();
                                            move || format!("bot-tool-{capability}-{id}")
                                        })
                                        .role(Role::Button)
                                        .aria_label(format!(
                                            "{}: {}",
                                            capability.label(),
                                            value.label()
                                        ))
                                        .aria_selected(selected)
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .text_size(px(12.))
                                        .border_1()
                                        .border_color(content(if selected { 0.2 } else { 0.06 }))
                                        .when(selected, |d| {
                                            d.bg(content(0.08)).text_color(content(1.))
                                        })
                                        .when(!selected, |d| d.text_color(content(0.55)))
                                        .hover(|s| s.bg(content(0.05)))
                                        .child(value.label())
                                        .on_click(cx.listener({
                                            let bot_id = bot_id.clone();
                                            move |this, _, _, cx| {
                                                this.set_bot_capability(
                                                    &bot_id, capability, value, cx,
                                                );
                                            }
                                        }))
                                },
                            ))
                            .into_any_element(),
                    )
                    .border_t_1()
                    .border_color(content(0.04))
                }),
            )
            .into_any_element()
    }
    fn heartbeat_intervals(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let enabled = bot.heartbeat_minutes > 0;
        div()
            .flex()
            .gap_1()
            .children(heartbeat::INTERVALS.iter().map(|&minutes| {
                let selected = enabled && bot.heartbeat_minutes == minutes;
                let label = if minutes < 60 {
                    format!("{minutes}m")
                } else {
                    format!("{}h", minutes / 60)
                };
                div()
                    .id(("bot-heartbeat-interval", minutes as usize))
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .aria_selected(selected)
                    .px_2()
                    .py_0p5()
                    .rounded_md()
                    .text_size(px(12.))
                    .border_1()
                    .border_color(content(if selected { 0.2 } else { 0.06 }))
                    .when(selected, |d| d.bg(content(0.08)).text_color(content(1.)))
                    .when(!selected, |d| d.text_color(content(0.55)))
                    .when(enabled, |d| d.hover(|s| s.bg(content(0.05))))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(id) = this.active.clone()
                            && let Some(m) = this.roster.get_mut(&id)
                            && m.heartbeat_minutes > 0
                        {
                            m.heartbeat_minutes = minutes;
                            this.save(cx);
                            cx.notify();
                        }
                    }))
            }))
            .into_any_element()
    }
    /// The Bot's proactivity: how much it says, the note cap and quiet hours.
    fn messaging_settings(&self, bot: &Bot, cx: &mut Context<Self>) -> AnyElement {
        let off = bot.proactivity == Proactivity::Off;
        let explain = match bot.proactivity {
            Proactivity::Off => {
                "Only replies and cards. It adds no progress notes or narration messages of its own."
            }
            Proactivity::Milestones => {
                "A short progress note when something worth knowing happens, plus messages for events or failed automations."
            }
            Proactivity::Narrated => {
                "A note at each meaningful step, and messages for successful automations too."
            }
        };
        let levels = div().flex().gap_1().children(Proactivity::ALL.map(|level| {
            self.bot_choice(
                format!("bot-proactivity-{}", level.id()),
                level.label(),
                bot.proactivity == level,
                move |m| m.proactivity = level,
                cx,
            )
        }));
        let caps = div()
            .flex()
            .gap_1()
            .children((1..=MAX_NOTES_PER_TURN).map(|cap| {
                self.bot_choice(
                    format!("bot-notes-per-turn-{cap}"),
                    &cap.to_string(),
                    bot.notes_per_turn == cap,
                    move |m| m.notes_per_turn = cap,
                    cx,
                )
            }));
        let quiet = self.switch(
            "bot-quiet-hours",
            bot.quiet_hours.is_some(),
            false,
            |m, on| m.quiet_hours = on.then(|| QuietHours::new("22:00", "08:00").ok()).flatten(),
            cx,
        );
        card()
            .child(setting("Narration in chat", Some(explain), levels.into_any_element()))
            .child(
                setting("Progress notes per turn", None, caps.into_any_element())
                    .when(off, |d| d.opacity(0.4))
                    .border_t_1()
                    .border_color(content(0.04)),
            )
            .child(
                switch_setting(
                    "Quiet hours",
                    "Nothing unprompted in this window. It still answers you, and habits and automations still run.",
                    false,
                    quiet,
                )
                .border_t_1()
                .border_color(content(0.04)),
            )
            .when_some(bot.quiet_hours.as_ref(), |card, window| {
                card.child(
                    setting("From", None, self.quiet_stepper(true, window, cx))
                        .border_t_1()
                        .border_color(content(0.04)),
                )
                .child(
                    setting("Until", None, self.quiet_stepper(false, window, cx))
                        .border_t_1()
                        .border_color(content(0.04)),
                )
            })
            .into_any_element()
    }
    fn quiet_stepper(
        &self,
        start: bool,
        window: &QuietHours,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let end = if start { "from" } else { "to" };
        let step = |id: &str, label: &str, minutes: i32, cx: &mut Context<Self>| {
            self.bot_choice(
                format!("bot-quiet-{end}-{id}"),
                label,
                false,
                move |m| {
                    m.quiet_hours = m
                        .quiet_hours
                        .as_ref()
                        .map(|window| window.nudged(start, minutes));
                },
                cx,
            )
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(step("earlier", "−", -30, cx))
            .child(
                div()
                    .font_features(crate::right_panel::tabular())
                    .child(if start {
                        window.from.clone()
                    } else {
                        window.to.clone()
                    }),
            )
            .child(step("later", "+", 30, cx))
            .into_any_element()
    }
    /// One option of a segmented Bot setting.
    fn bot_choice(
        &self,
        id: String,
        label: &str,
        selected: bool,
        change: impl Fn(&mut Bot) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selector = id.clone();
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(id)
            .aria_selected(selected)
            .px_2()
            .py_0p5()
            .rounded_md()
            .text_size(px(12.))
            .border_1()
            .border_color(content(if selected { 0.2 } else { 0.06 }))
            .when(selected, |d| d.bg(content(0.08)).text_color(content(1.)))
            .when(!selected, |d| d.text_color(content(0.55)))
            .hover(|s| s.bg(content(0.05)))
            .child(label.to_string())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(id) = this.active.clone() {
                    if let Some(m) = this.roster.get_mut(&id) {
                        change(m);
                    }
                    this.configure_chat(&id, cx);
                    this.save(cx);
                    cx.notify();
                }
            }))
            .into_any_element()
    }
    fn switch(
        &self,
        id: &'static str,
        on: bool,
        disabled: bool,
        change: fn(&mut Bot, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(id)
            .role(Role::Switch)
            .aria_label(id)
            .aria_selected(on)
            .w(px(36.))
            .h(px(20.))
            .flex_shrink_0()
            .rounded_full()
            .bg(if on { accent_color() } else { content(0.2) })
            .child(
                div()
                    .size(px(16.))
                    .mt(px(2.))
                    .ml(px(if on { 18. } else { 2. }))
                    .rounded_full()
                    .bg(gpui::white()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if disabled {
                    return;
                }
                if let Some(id) = this.active.clone() {
                    if let Some(m) = this.roster.get_mut(&id) {
                        change(m, !on);
                    }
                    this.configure_chat(&id, cx);
                    this.save(cx);
                }
            }))
            .into_any_element()
    }
    /// BotMenu, beside the row's options button or at a right-click.
    pub(super) fn open_options(
        &mut self,
        id: &str,
        at: Option<gpui::Point<gpui::Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bot) = self.roster.get(id).cloned() else {
            return;
        };
        let archived = bot.archived;
        let pinned = bot.pinned;
        let category_items = self.category_menu_items(&bot);
        self.profile = None;
        let editor = cx.new(|cx| LookEditor::new(bot, cx));
        let focus = editor.read(cx).name.focus_handle(cx);
        let changed = cx.subscribe(&editor, |this, _, event: &LookChanged, cx| {
            if let Some(bot) = this.roster.get_mut(&event.bot.id) {
                bot.name = event.bot.name.clone();
                bot.mascot = event.bot.mascot.clone();
                bot.color = event.bot.color;
            }
            this.configure_chat(&event.bot.id, cx);
            this.save(cx);
        });
        let submitted = cx.subscribe(&editor, |this, _, _: &LookSubmitted, cx| {
            this.menu = None;
            cx.notify();
        });
        let menu = cx.new(|cx| {
            let mut items: Vec<MenuItem> = vec![
                MenuItem::Custom(AnyView::from(editor), focus.clone()),
                MenuItem::Separator,
                MenuAction::new("pin", if pinned { "Unpin bot" } else { "Pin bot" })
                    .icon(if pinned { "pin-off" } else { "pin" })
                    .into(),
            ];
            items.extend(category_items);
            items.extend([
                MenuItem::Separator,
                MenuAction::new("profile", "Profile")
                    .icon("account-user")
                    .into(),
                MenuAction::new("background", "Background image")
                    .icon("image-add")
                    .into(),
                MenuAction::new("export-template", "Export template…")
                    .icon("share")
                    .into(),
                MenuAction::new("import-template", "Import template…")
                    .icon("arrow-down")
                    .into(),
                MenuItem::from(if archived {
                    MenuAction::new("restore", "Restore bot").icon("rotate-ccw")
                } else {
                    MenuAction::new("archive", "Archive bot").icon("archive")
                }),
                MenuAction::new("delete", "Delete bot…")
                    .icon("trash")
                    .danger()
                    .into(),
            ]);
            Menu::new("Bot options", items, window, cx)
                .width(280.)
                .style(MenuStyle::Group)
        });
        let target = id.to_string();
        let picked = cx.subscribe_in(&menu, window, move |this, _, event: &MenuEvent, w, cx| {
            this.menu = None;
            if let MenuEvent::Picked(action, _) = event {
                match action.as_ref() {
                    "pin" => this.toggle_pin(&target, cx),
                    "profile" => this.open_profile(&target, w, cx),
                    "background" => this.open_background(&target, w, cx),
                    "export-template" => this.export_template_dialog(Some(target.clone()), cx),
                    "import-template" => this.choose_template_import(cx),
                    "archive" => this.archive_bot(&target, true, cx),
                    "restore" => this.archive_bot(&target, false, cx),
                    "delete" => this.delete_bot(&target, w, cx),
                    action if action.starts_with("category:") => {
                        let category = &action["category:".len()..];
                        if category == "new" {
                            this.open_category_editor(
                                CategoryEdit::Create {
                                    assign: Some(target.clone()),
                                },
                                w,
                                cx,
                            );
                            return;
                        } else if category == "none" {
                            this.assign_category(&target, None, cx);
                        } else {
                            this.assign_category(&target, Some(category), cx);
                        }
                    }
                    "rename-category" => {
                        if let Some(category) = this
                            .roster
                            .get(&target)
                            .and_then(|bot| bot.category.clone())
                        {
                            this.open_category_editor(CategoryEdit::Rename { id: category }, w, cx);
                            return;
                        }
                    }
                    "delete-category" => {
                        if let Some(category) = this
                            .roster
                            .get(&target)
                            .and_then(|bot| bot.category.clone())
                        {
                            this.delete_category(&category, cx);
                        }
                    }
                    _ => {}
                }
            }
            cx.notify();
        });
        self.menu_anchor = match at {
            Some(at) => Anchor::Point(at),
            None => self
                .rail_bounds
                .get(id)
                .cloned()
                .map(Anchor::Slot)
                .unwrap_or_else(|| Anchor::Slot(self.settings_anchor.clone())),
        };
        self.menu = Some((id.into(), menu, vec![changed, submitted, picked]));
        window.focus(&focus, cx);
        cx.notify();
    }
    pub(super) fn options_surface(&self, cx: &App) -> Option<AnyElement> {
        self.menu.as_ref().map(|(_, menu, _)| {
            menu_popover(menu, self.menu_anchor.clone(), cx)
                .without_animation()
                .side(Side::Right)
                .priority(90)
                .gap(0.)
                .into_any_element()
        })
    }
    pub(super) fn picker_surface(&self, cx: &App) -> Option<AnyElement> {
        self.picker.as_ref().map(|p| {
            menu_popover(&p.menu, p.anchor.clone(), cx)
                .align(p.align)
                .without_animation()
                .priority(90)
                .width(p.width)
                .into_any_element()
        })
    }
    fn open_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chat() else {
            return;
        };
        let view = chat.read(cx);
        let provider = view.summary.provider.clone();
        let model = view.bot_model();
        let project = view.summary.cwd.clone();
        let account = view.settings.account.clone();
        let list = cx.new(|cx| ModelList::new_for(provider, model, &project, account, cx));
        let focus = list.read(cx).search_focus(cx);
        let picked = cx.subscribe(&list, |this, _, picked: &ModelPicked, cx| {
            if let Some(view) = this.chat()
                && let Err(e) = view.update(cx, |v, cx| {
                    v.bot_config(picked.0.clone(), picked.1.clone(), HashMap::new(), cx)
                })
            {
                this.error = Some(e);
            }
            this.picker = None;
            this.changed(cx);
        });
        let menu = cx.new(|cx| {
            Menu::new(
                "Model",
                vec![MenuItem::Custom(list.into(), focus)],
                window,
                cx,
            )
            .width(400.)
        });
        let closed = cx.subscribe(&menu, |this, _, _: &MenuEvent, cx| {
            this.picker = None;
            cx.notify();
        });
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.model_anchor.clone()),
            width: 400.,
            align: crate::popover::Align::Start,
            _events: vec![picked, closed],
        });
        cx.notify();
    }
    pub(super) fn set_bot_fallback(
        &mut self,
        change: impl FnOnce(&mut Option<native_code_core::agent::FallbackTarget>),
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active.clone() else {
            return;
        };
        let Some(bot) = self.roster.get_mut(&id) else {
            return;
        };
        change(&mut bot.fallback);
        bot.fallback = bot
            .fallback
            .take()
            .and_then(native_code_core::agent::FallbackTarget::normalized);
        self.save(cx);
        self.configure_chat(&id, cx);
        self.changed(cx);
    }
    fn open_fallback_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bot) = self.current().cloned() else {
            return;
        };
        let chat = self.chat();
        let project = chat
            .as_ref()
            .map(|view| view.read(cx).summary.cwd.clone())
            .unwrap_or_default();
        let own_harness = chat
            .as_ref()
            .map(|view| view.read(cx).summary.provider.clone())
            .unwrap_or_else(|| Kind::Codex.id().to_owned());
        let existing = bot.fallback.clone();
        let harness = existing
            .as_ref()
            .map(|target| target.harness.clone())
            .unwrap_or_else(|| own_harness.clone());
        let current = existing
            .as_ref()
            .filter(|target| target.harness == harness)
            .map(|target| target.model.clone());
        let profile = if harness == own_harness {
            chat.as_ref()
                .map(|view| view.read(cx).settings.account.clone())
                .unwrap_or_default()
        } else if let Some(kind) = Kind::parse(&harness) {
            crate::accounts::get(cx)
                .map(|center| center.read(cx).selected(kind, &project))
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let list = cx.new(|cx| ModelList::new_for(harness, current, &project, profile, cx));
        let focus = list.read(cx).search_focus(cx);
        let picked = cx.subscribe(&list, |this, _, picked: &ModelPicked, cx| {
            let profile = if let Some(chat) = this.chat()
                && chat.read(cx).summary.provider == picked.0
            {
                chat.read(cx).settings.account.clone()
            } else {
                Default::default()
            };
            let model = picked.1.clone().or_else(|| {
                if let Some(kind) = Kind::parse(&picked.0) {
                    native_code_core::catalog::cached_models_for(kind, &profile).and_then(
                        |models| {
                            models
                                .iter()
                                .find(|model| model.default)
                                .or_else(|| models.first())
                                .map(|model| model.id.clone())
                        },
                    )
                } else {
                    native_code_core::engines::find_checked(&picked.0)
                        .ok()
                        .and_then(|engine| engine.model)
                }
            });
            if let Some(model) = model {
                this.set_bot_fallback(
                    |fallback| {
                        let same = fallback.as_ref().is_some_and(|target| {
                            target.harness == picked.0 && target.model == model
                        });
                        let previous = fallback.clone();
                        *fallback = Some(native_code_core::agent::FallbackTarget {
                            harness: picked.0.clone(),
                            model,
                            model_settings: if same {
                                previous
                                    .as_ref()
                                    .map(|target| target.model_settings.clone())
                                    .unwrap_or_default()
                            } else {
                                Default::default()
                            },
                            effort: if same {
                                previous.as_ref().and_then(|target| target.effort.clone())
                            } else {
                                None
                            },
                        });
                    },
                    cx,
                );
            }
            this.picker = None;
            cx.notify();
        });
        let items = vec![
            MenuAction::new("fallback-off", "No fallback")
                .checked(bot.fallback.is_none())
                .into(),
            MenuItem::Separator,
            MenuItem::Custom(list.into(), focus),
        ];
        let menu = cx.new(|cx| Menu::new("Fallback on quota limit", items, window, cx).width(400.));
        let closed = cx.subscribe(&menu, |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(id, _) = event
                && id.as_ref() == "fallback-off"
            {
                this.set_bot_fallback(|fallback| *fallback = None, cx);
            }
            this.picker = None;
            cx.notify();
        });
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.fallback_model_anchor.clone()),
            width: 400.,
            align: crate::popover::Align::Start,
            _events: vec![picked, closed],
        });
        cx.notify();
    }
    fn open_fallback_effort_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bot) = self.current().cloned() else {
            return;
        };
        let Some(target) = bot.fallback.clone() else {
            return;
        };
        let chat = self.chat();
        let project = chat
            .as_ref()
            .map(|view| view.read(cx).summary.cwd.clone())
            .unwrap_or_default();
        let profile = if chat
            .as_ref()
            .is_some_and(|view| view.read(cx).summary.provider == target.harness)
        {
            chat.as_ref()
                .map(|view| view.read(cx).settings.account.clone())
                .unwrap_or_default()
        } else if let Some(kind) = Kind::parse(&target.harness) {
            crate::accounts::get(cx)
                .map(|center| center.read(cx).selected(kind, &project))
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let efforts = Kind::parse(&target.harness)
            .and_then(|kind| {
                native_code_core::catalog::cached_models_for(kind, &profile)
                    .and_then(|models| models.into_iter().find(|model| model.id == target.model))
                    .map(|model| native_code_core::app_access::effort_choices(kind, &model))
            })
            .unwrap_or_default();
        let mut items: Vec<MenuItem> = vec![
            MenuAction::new("fallback-effort:", "Model default")
                .checked(target.effort.is_none())
                .into(),
        ];
        items.extend(efforts.iter().map(|(value, name)| {
            MenuAction::new(
                format!("fallback-effort:{value}"),
                crate::conversation::effort_name(name),
            )
            .checked(target.effort.as_deref() == Some(value.as_str()))
            .into()
        }));
        let menu = cx.new(|cx| Menu::new("Fallback effort", items, window, cx));
        let picked = cx.subscribe(&menu, |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(id, _) = event
                && let Some(value) = id.strip_prefix("fallback-effort:")
            {
                let value = (!value.is_empty()).then(|| value.to_owned());
                this.set_bot_fallback(
                    |fallback| {
                        if let Some(target) = fallback {
                            target.effort = value;
                        }
                    },
                    cx,
                );
            }
            this.picker = None;
            cx.notify();
        });
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.fallback_effort_anchor.clone()),
            width: 228.,
            align: crate::popover::Align::Start,
            _events: vec![picked],
        });
        cx.notify();
    }
    /// What sessions it starts run on, as its settings show it.
    fn subsession_choice(&self, bot: &Bot, cx: &App) -> SubsessionChoice {
        let set = bot.subsessions.clone().unwrap_or_default();
        let chat = self.chat();
        let own = chat
            .as_ref()
            .map(|v| v.read(cx).summary.provider.clone())
            .unwrap_or_else(|| "codex".into());
        let harness = set.harness.clone().unwrap_or(own);
        let kind = Kind::parse(&harness);
        let profile = chat
            .as_ref()
            .filter(|v| v.read(cx).summary.provider == harness)
            .map(|v| v.read(cx).settings.account.clone())
            .or_else(|| {
                let kind = Kind::parse(&harness)?;
                let project = chat.as_ref().map(|v| v.read(cx).summary.cwd.clone())?;
                crate::accounts::get(cx).map(|c| c.read(cx).selected(kind, &project))
            })
            .unwrap_or_default();
        let models = kind
            .and_then(|kind| native_code_core::catalog::cached_models_for(kind, &profile))
            .unwrap_or_default();
        // Inherited, its effort levels are those of the Bot's own model.
        let model = if set.harness.is_some() {
            set.model.clone()
        } else {
            chat.as_ref().and_then(|v| v.read(cx).bot_model())
        };
        let entry = model
            .as_deref()
            .and_then(|id| models.iter().find(|m| m.id == id));
        let entry = entry.or_else(|| {
            set.harness
                .is_some()
                .then(|| models.iter().find(|m| m.default).or(models.first()))
                .flatten()
        });
        let model_label = match &set.harness {
            None => format!("Same as {}", bot.label()),
            Some(_) => entry
                .map(|m| m.name.clone())
                .or(set.model.clone())
                .unwrap_or_else(|| native_code_core::engines::harness_label(&harness)),
        };
        let efforts = entry
            .map(|m| native_code_core::app_access::effort_choices_for(&harness, m))
            .unwrap_or_default();
        let effort_label = match &set.effort {
            Some(effort) => efforts
                .iter()
                .find(|(value, _)| value == effort)
                .map(|(_, name)| name.clone())
                .unwrap_or_else(|| effort.clone()),
            None if set.harness.is_none() => format!("Same as {}", bot.label()),
            None => "Model default".into(),
        };
        SubsessionChoice {
            provider: set.harness.is_some().then_some(harness.clone()),
            kind: harness,
            profile,
            current_model: entry.map(|m| m.id.clone()),
            model_label: model_label.into(),
            efforts,
            effort_label: effort_label.into(),
        }
    }
    fn set_subsessions(
        &mut self,
        change: impl FnOnce(&mut native_code_core::bot::Subsessions),
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.active.clone()
            && let Some(bot) = self.roster.get_mut(&id)
        {
            let mut next = bot.subsessions.clone().unwrap_or_default();
            change(&mut next);
            bot.subsessions = next.normalized();
            self.save(cx);
            self.changed(cx);
        }
    }
    fn open_subsession_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bot) = self.current().cloned() else {
            return;
        };
        let inherited = bot.subsessions.as_ref().is_none_or(|s| s.harness.is_none());
        let choice = self.subsession_choice(&bot, cx);
        let project = self
            .chat()
            .map(|v| v.read(cx).summary.cwd.clone())
            .unwrap_or_default();
        let current = (!inherited).then_some(choice.current_model).flatten();
        let list = cx.new(|cx| {
            ModelList::new_for(choice.kind.clone(), current, &project, choice.profile, cx)
        });
        let focus = list.read(cx).search_focus(cx);
        let picked = cx.subscribe(&list, |this, _, picked: &ModelPicked, cx| {
            let harness = picked.0.clone();
            let model = picked.1.clone();
            this.set_subsessions(
                |s| {
                    // An effort set for another model may not fit this one.
                    if s.harness.as_deref() != Some(harness.as_str()) || s.model != model {
                        s.effort = None;
                    }
                    s.harness = Some(harness);
                    s.model = model;
                },
                cx,
            );
            this.picker = None;
            cx.notify();
        });
        let items = vec![
            MenuAction::new("subsessions:inherit", format!("Same as {}", bot.label()))
                .checked(inherited)
                .into(),
            MenuItem::Separator,
            MenuItem::Custom(list.into(), focus),
        ];
        let menu = cx.new(|cx| Menu::new("Model", items, window, cx).width(400.));
        let closed = cx.subscribe(&menu, |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(id, _) = event
                && id == "subsessions:inherit"
            {
                this.set_subsessions(
                    |s| {
                        s.harness = None;
                        s.model = None;
                        s.effort = None;
                    },
                    cx,
                );
            }
            this.picker = None;
            cx.notify();
        });
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.subsession_model_anchor.clone()),
            width: 400.,
            align: crate::popover::Align::Start,
            _events: vec![picked, closed],
        });
        cx.notify();
    }
    fn open_subsession_effort_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bot) = self.current().cloned() else {
            return;
        };
        let choice = self.subsession_choice(&bot, cx);
        let effort = bot.subsessions.as_ref().and_then(|s| s.effort.clone());
        let unset = if bot.subsessions.as_ref().is_none_or(|s| s.harness.is_none()) {
            format!("Same as {}", bot.label())
        } else {
            "Model default".into()
        };
        let mut items: Vec<MenuItem> = vec![
            MenuAction::new("effort:", unset)
                .checked(effort.is_none())
                .into(),
        ];
        items.extend(choice.efforts.iter().map(|(value, name)| {
            MenuAction::new(format!("effort:{value}"), name.clone())
                .checked(effort.as_deref() == Some(value.as_str()))
                .into()
        }));
        let menu = cx.new(|cx| Menu::new("Effort", items, window, cx));
        let picked = cx.subscribe(&menu, |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(id, _) = event
                && let Some(value) = id.strip_prefix("effort:")
            {
                let value = (!value.is_empty()).then(|| value.to_owned());
                this.set_subsessions(|s| s.effort = value, cx);
            }
            this.picker = None;
            cx.notify();
        });
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.subsession_effort_anchor.clone()),
            width: 228.,
            align: crate::popover::Align::Start,
            _events: vec![picked],
        });
        cx.notify();
    }
    fn open_model_option(
        &mut self,
        label: SharedString,
        choices: Vec<MenuAction>,
        anchor: AnchorSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let menu = cx.new(|cx| {
            Menu::new(
                label,
                choices.into_iter().map(Into::into).collect(),
                window,
                cx,
            )
        });
        let picked = cx.subscribe(&menu, |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(id, _) = event
                && let Some(chat) = this.chat()
                && let Err(e) = chat.update(cx, |v, cx| v.bot_pick_model_option(id, cx))
            {
                this.error = Some(e);
            }
            this.picker = None;
            this.changed(cx);
        });
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(anchor),
            width: 228.,
            align: crate::popover::Align::Start,
            _events: vec![picked],
        });
        cx.notify();
    }
    fn open_access_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = self
            .chat()
            .map(|chat| chat.read(cx).bot_access_options())
            .unwrap_or_default();
        let menu = cx.new(|cx| {
            Menu::new("Permissions", options, window, cx)
                .style(MenuStyle::Access)
                .width(288.)
        });
        let picked = cx.subscribe(&menu, |this, _, event: &MenuEvent, cx| {
            if let MenuEvent::Picked(id, _) = event
                && let Some(view) = this.chat()
            {
                view.update(cx, |v, cx| {
                    v.bot_access(
                        AccessMode::from_id(id.strip_prefix("access:").unwrap_or(id)),
                        cx,
                    )
                });
            }
            this.picker = None;
            cx.notify();
        });
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.access_anchor.clone()),
            width: 288.,
            align: crate::popover::Align::Start,
            _events: vec![picked],
        });
        cx.notify();
    }
    fn pick_project(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let projects = self
            .owner
            .upgrade()
            .map(|owner| owner.read(cx).workspace.projects.clone())
            .unwrap_or_default();
        // Only folders of the computer it runs on are any use to it.
        let runs = self.roster.get(id).cloned().unwrap_or_default();
        let projects: Vec<String> = projects
            .into_iter()
            .filter(|path| runs.reaches(path))
            .collect();
        let bot = id.to_string();
        let paths = projects.clone();
        let mut items: Vec<MenuItem> = projects
            .into_iter()
            .enumerate()
            .map(|(ix, path)| {
                let label = native_code_core::remote::parse_remote_path(&path)
                    .map_or(path, |remote| remote.host_path);
                MenuAction::new(format!("project:{ix}"), label).into()
            })
            .collect();
        items.push(MenuItem::Separator);
        items.push(
            MenuAction::new(
                "browse",
                match &runs.machine {
                    Some(machine) => format!("Open folder on {}…", machine.name),
                    None => "Open project…".into(),
                },
            )
            .into(),
        );
        let menu = cx.new(|cx| Menu::new("Add project", items, window, cx).width(300.));
        let picked = cx.subscribe_in(
            &menu,
            window,
            move |this, _, event: &MenuEvent, window, cx| {
                this.picker = None;
                if let MenuEvent::Picked(action, _) = event {
                    if action == "browse" && runs.machine.is_some() {
                        this.browse_machine(&bot, window, cx);
                    } else if action == "browse" {
                        this.browse_project(&bot, cx);
                    } else if let Some(path) = action
                        .strip_prefix("project:")
                        .and_then(|n| n.parse::<usize>().ok())
                        .and_then(|ix| paths.get(ix))
                    {
                        this.add_project(&bot, path.clone(), cx);
                    }
                }
                cx.notify();
            },
        );
        self.picker = Some(OpenPicker {
            menu,
            anchor: Anchor::Slot(self.projects_anchor.clone()),
            width: 300.,
            align: crate::popover::Align::Start,
            _events: vec![picked],
        });
        cx.notify();
    }
    pub(crate) fn add_project(&mut self, id: &str, path: String, cx: &mut Context<Self>) {
        if let Some(m) = self.roster.get_mut(id) {
            m.projects.push(path);
            m.normalize();
        }
        self.configure_chat(id, cx);
        self.save(cx);
    }
    fn browse_project(&mut self, id: &str, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add project".into()),
        });
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    this.add_project(&id, path.to_string_lossy().into(), cx)
                });
            }
        })
        .detach();
    }
    fn open_background(&mut self, id: &str, window: &Window, cx: &mut Context<Self>) {
        let Some(bot) = self.roster.get(id).cloned() else {
            return;
        };
        let view = cx.new(|cx| {
            BackgroundDialog::new(
                format!("bot:{id}"),
                ProjectAppearance {
                    name: bot.label(),
                    color: Some(bot.color),
                    mascot: Some(bot.mascot),
                    background: bot.background,
                    ..Default::default()
                },
                cx,
            )
        });
        let id = id.to_string();
        let events = cx.subscribe(
            &view,
            move |this, _, event: &BackgroundEvent, cx| match event {
                BackgroundEvent::Changed(appearance) => {
                    if let Some(bot) = this.roster.get_mut(&id) {
                        bot.background = appearance.background.clone();
                    }
                    this.save(cx);
                }
                BackgroundEvent::Close => {
                    this.background = None;
                    cx.notify();
                }
            },
        );
        let width = window.viewport_size().width.as_f32();
        let at = gpui::point(px((width - 640.) / 2.), px(50.));
        self.background = Some((view, events, at));
        cx.notify();
    }
    pub(super) fn background_modal(&self) -> Option<AnyElement> {
        let (view, _, at) = self.background.as_ref()?;
        Some(
            popover("bot-background", Anchor::Point(*at))
                .modal_surface(false)
                .without_animation()
                .priority(100)
                .width(640.)
                .child(view.clone())
                .into_any_element(),
        )
    }
    pub(crate) fn finish_reorder(&mut self, cx: &mut Context<Self>) {
        if let Some((id, _, Some(over))) = self.drag.take()
            && self.skip_click
        {
            let mut ids = self.rail_ids.clone();
            if let Some((from, to)) = ids
                .iter()
                .position(|s| s == &id)
                .zip(ids.iter().position(|s| s == &over))
            {
                let id = ids.remove(from);
                ids.insert(to, id);
                self.roster.reorder(&ids);
                self.save(cx);
            }
        }
    }
}

/// The model and effort for sessions a Bot starts, as its settings show it.
struct SubsessionChoice {
    /// Set only when a provider is picked; inherited shows no logo.
    provider: Option<String>,
    kind: String,
    profile: native_code_core::accounts::Profile,
    current_model: Option<String>,
    model_label: SharedString,
    efforts: Vec<(String, String)>,
    effort_label: SharedString,
}
