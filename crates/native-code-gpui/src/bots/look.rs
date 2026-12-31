//! What a Bot looks like, and where to choose it: a live preview to play
//! with, and one group of options at a time.
use super::avatar::{Avatar, Cue};
use super::*;
use gpui::{FontWeight, Stateful};
use native_code_core::botijo::{CAST, Eyes, Finish, Gesture, Identity, Shape, State};
use std::time::Duration;

pub(super) struct LookChanged {
    pub(super) bot: Bot,
}
/// Enter in the name field: BotMenu commits the name and closes.
pub(super) struct LookSubmitted;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Cast,
    Shape,
    Eyes,
    Finish,
    Mood,
}

impl Group {
    const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Cast, "cast", "Cast"),
        (Self::Shape, "shape", "Shape"),
        (Self::Eyes, "eyes", "Eyes"),
        (Self::Finish, "finish", "Finish"),
        (Self::Mood, "mood", "Mood"),
    ];
}

/// The states a Bot can rest in.
const MOODS: [State; 18] = [
    State::Idle,
    State::Happy,
    State::Excited,
    State::Laughing,
    State::Love,
    State::Shy,
    State::Success,
    State::Surprised,
    State::Listening,
    State::Searching,
    State::Confused,
    State::Waiting,
    State::Sleeping,
    State::Sad,
    State::Scared,
    State::Angry,
    State::Warning,
    State::Dizzy,
];

/// What to call each reaction, and the status that sets it off.
const REACTIONS: [(&str, &str); 6] = [
    ("Think", "thinking"),
    ("Work", "working"),
    ("Reply", "speaking"),
    ("Ask", "waiting"),
    ("Done", "success"),
    ("Fail", "error"),
];

const TRICKS: [Gesture; 7] = [
    Gesture::Nod,
    Gesture::Spin,
    Gesture::Wink,
    Gesture::Flip,
    Gesture::Gasp,
    Gesture::Shake,
    Gesture::Pop,
];

const COLOR_NAMES: [&str; 9] = [
    "Blue", "Coral", "Yellow", "Green", "Pink", "Purple", "Teal", "Orange", "Indigo",
];

/// Height of the options, the same for every group.
const OPTIONS: f32 = 116.;
const GAP: f32 = 4.;
const REACTION: Duration = Duration::from_secs(4);

pub(super) struct LookEditor {
    bot: Bot,
    pub(super) name: Entity<Input>,
    /// In the Bot's settings, where its name has a field of its own.
    settings: bool,
    group: Group,
    /// The status being tried on the preview.
    reaction: Option<&'static str>,
    tricks: u64,
    settle: Option<gpui::Task<()>>,
    custom_open: bool,
    custom: Entity<super::color_picker::ColorPicker>,
    pub(super) focus: gpui::FocusHandle,
    _events: Vec<Subscription>,
}
impl EventEmitter<LookChanged> for LookEditor {}
impl EventEmitter<LookSubmitted> for LookEditor {}

impl LookEditor {
    pub(super) fn new(bot: Bot, settings: bool, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| {
            let mut f = Input::field("Bot name", bot.label(), content(0.45), cx);
            f.set_text(bot.name.clone(), cx);
            f
        });
        let custom = cx.new(|cx| super::color_picker::ColorPicker::new(bot.color, cx));
        let events = vec![
            cx.subscribe(
                &custom,
                |this, _, event: &super::color_picker::Picked, cx| {
                    this.bot.color = event.0;
                    this.changed(cx);
                },
            ),
            cx.subscribe(&name, |this, input, _: &input::Changed, cx| {
                this.bot.name = input.read(cx).content.chars().take(40).collect();
                this.changed(cx);
            }),
            cx.subscribe(&name, |_, _, _: &input::Submitted, cx| {
                cx.emit(LookSubmitted)
            }),
        ];
        Self {
            bot,
            name,
            settings,
            group: Group::Cast,
            reaction: None,
            tricks: 0,
            settle: None,
            custom_open: false,
            custom,
            focus: cx.focus_handle(),
            _events: events,
        }
    }

    fn changed(&self, cx: &mut Context<Self>) {
        cx.emit(LookChanged {
            bot: self.bot.clone(),
        });
        cx.notify();
    }

    fn identity(&self) -> Identity {
        Identity::from_id(&self.bot.mascot).unwrap_or_else(|| Identity::from_name(&self.bot.mascot))
    }

    fn wear(&mut self, identity: Identity, cx: &mut Context<Self>) {
        self.bot.mascot = identity.id();
        self.changed(cx);
    }

    /// Someone new altogether, who keeps the colour and the mood.
    fn shuffle(&mut self, cx: &mut Context<Self>) {
        let seed = bot::new_id();
        let finish = seed.bytes().map(usize::from).sum::<usize>() % Finish::ALL.len();
        let identity = Identity {
            finish: Finish::ALL[finish],
            mood: self.identity().mood,
            ..Identity::from_name(&seed)
        };
        self.wear(identity, cx);
    }

    fn react(&mut self, status: &'static str, cx: &mut Context<Self>) {
        self.reaction = (self.reaction != Some(status)).then_some(status);
        self.settle = self.reaction.map(|_| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REACTION).await;
                let _ = this.update(cx, |this, cx| {
                    this.reaction = None;
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    fn stage(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let color: gpui::Hsla = rgb(self.bot.color).into();
        let (side, height) = if self.settings {
            (92., 164.)
        } else {
            (72., 132.)
        };
        let cue: Option<Cue> = (self.tricks > 0).then(|| {
            let trick = TRICKS[(self.tricks - 1) as usize % TRICKS.len()];
            (self.tricks, trick)
        });
        div()
            .relative()
            .h(px(height))
            .rounded_lg()
            .border_1()
            .border_color(content(0.08))
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(color.opacity(0.16), 0.),
                gpui::linear_color_stop(color.opacity(0.03), 1.),
            ))
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .pt(px(14.))
            .pb_2()
            .child(
                div()
                    .id("bot-look-preview")
                    .debug_selector(|| "bot-look-preview".into())
                    .role(Role::Button)
                    .aria_label("Play with the avatar")
                    .rounded_full()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .child(
                        Avatar::new(
                            &self.bot.mascot,
                            self.bot.color,
                            self.reaction.unwrap_or("idle"),
                            side,
                            false,
                        )
                        .id("bot-look-avatar")
                        .cue(cue),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tricks += 1;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("bot-reactions")
                    .role(Role::Group)
                    .aria_label("Try a reaction")
                    .flex()
                    .gap(px(2.))
                    .children(REACTIONS.into_iter().map(|(label, status)| {
                        let playing = self.reaction == Some(status);
                        div()
                            .id(SharedString::from(format!("bot-reaction-{status}")))
                            .debug_selector(move || format!("bot-reaction-{status}"))
                            .role(Role::Button)
                            .aria_label(format!("Try {}", label.to_lowercase()))
                            .aria_selected(playing)
                            .px(px(7.))
                            .py(px(2.))
                            .rounded_full()
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .text_size(px(11.))
                            .line_height(px(15.))
                            .font_weight(FontWeight::MEDIUM)
                            .tab_index(0)
                            .focus_visible(crate::primitives::focus_ring)
                            .cursor_pointer()
                            .map(|d| {
                                if playing {
                                    d.bg(content(0.14)).text_color(content(1.))
                                } else {
                                    d.text_color(content(0.55))
                                        .hover(|s| s.bg(content(0.07)).text_color(content(0.9)))
                                }
                            })
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| this.react(status, cx)))
                    })),
            )
            .child(
                div()
                    .id("bot-look-shuffle")
                    .debug_selector(|| "bot-look-shuffle".into())
                    .role(Role::Button)
                    .aria_label("Shuffle the avatar")
                    .absolute()
                    .top(px(6.))
                    .right(px(6.))
                    .size(px(24.))
                    .rounded_md()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(content(0.5))
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .hover(|s| s.bg(content(0.08)).text_color(content(0.9)))
                    .child(icon("sparkles", 14.))
                    .on_click(cx.listener(|this, _, _, cx| this.shuffle(cx))),
            )
    }

    fn groups(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("bot-look-groups")
            .role(Role::TabList)
            .aria_label("Avatar options")
            .flex()
            .gap(px(2.))
            .rounded_lg()
            .bg(content(0.06))
            .p(px(2.))
            .text_size(px(11.5))
            .line_height(px(16.))
            .children(Group::ALL.into_iter().map(|(group, id, label)| {
                let selected = self.group == group;
                div()
                    .id(SharedString::from(format!("bot-look-{id}")))
                    .debug_selector(move || format!("bot-look-{id}"))
                    .role(Role::Tab)
                    .aria_label(label)
                    .aria_selected(selected)
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .py(px(3.))
                    .font_weight(FontWeight::MEDIUM)
                    .tab_index(0)
                    .focus_visible(crate::primitives::focus_ring)
                    .cursor_pointer()
                    .map(|d| {
                        if selected {
                            d.bg(content(0.13)).text_color(content(1.))
                        } else {
                            d.text_color(content(0.55))
                                .hover(|s| s.text_color(content(1.)))
                        }
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.group = group;
                        cx.notify();
                    }))
            }))
    }

    /// The avatar as each option would leave it, in rows of the same width.
    fn options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let own = self.identity();
        let body = Identity { mood: None, ..own };
        let (id, label, columns, choices): (_, _, _, Vec<(&'static str, bool, Identity)>) =
            match self.group {
                Group::Cast => (
                    "bot-mascot",
                    "Avatar",
                    8,
                    CAST.into_iter()
                        .map(|(id, cast)| {
                            let mood = own.mood;
                            (id, cast == body, Identity { mood, ..cast })
                        })
                        .collect(),
                ),
                Group::Shape => (
                    "bot-shape",
                    "Shape",
                    6,
                    Shape::ALL
                        .into_iter()
                        .map(|shape| {
                            let chosen = shape == own.shape;
                            (shape.id(), chosen, Identity { shape, ..own })
                        })
                        .collect(),
                ),
                Group::Eyes => (
                    "bot-eyes",
                    "Eyes",
                    3,
                    Eyes::ALL
                        .into_iter()
                        .map(|eyes| (eyes.id(), eyes == own.eyes, Identity { eyes, ..own }))
                        .collect(),
                ),
                Group::Finish => (
                    "bot-finish",
                    "Finish",
                    3,
                    Finish::ALL
                        .into_iter()
                        .map(|finish| {
                            let chosen = finish == own.finish;
                            (finish.id(), chosen, Identity { finish, ..own })
                        })
                        .collect(),
                ),
                Group::Mood => (
                    "bot-mood",
                    "Mood",
                    6,
                    MOODS
                        .into_iter()
                        .map(|state| {
                            let mood = (state != State::Idle).then_some(state);
                            let name = if mood.is_some() { state.id() } else { "calm" };
                            (name, mood == own.mood, Identity { mood, ..own })
                        })
                        .collect(),
                ),
            };
        let rows = choices.len().div_ceil(columns);
        let height = (OPTIONS - GAP * (rows - 1) as f32) / rows as f32;
        let named = self.group == Group::Finish;
        let side = if named { 24. } else { (height - 8.).min(30.) };
        div()
            .id(SharedString::from(format!("{id}-options")))
            .role(Role::RadioGroup)
            .aria_label(label)
            .h(px(OPTIONS))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .children(choices.chunks(columns).enumerate().map(|(row, choices)| {
                div()
                    .flex()
                    .gap(px(GAP))
                    .children(choices.iter().enumerate().map(
                        |(column, (name, selected, identity))| {
                            let (index, identity) = (row * columns + column, *identity);
                            option_cell(id, index, name, *selected)
                                .h(px(height))
                                .gap_1p5()
                                .child(avatar::avatar(
                                    &identity.id(),
                                    self.bot.color,
                                    "idle",
                                    side,
                                    !selected,
                                ))
                                .when(named, |d| {
                                    d.justify_start().pl_2().child(
                                        div()
                                            .text_size(px(11.))
                                            .text_color(content(if *selected { 0.95 } else { 0.6 }))
                                            .child(crate::transcript::job_card::capitalized(name)),
                                    )
                                })
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.wear(identity, cx)),
                                )
                        },
                    ))
            }))
    }

    fn colors(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let preset = bot::COLORS_BOT.contains(&self.bot.color);
        let dot = || div().size(px(16.)).rounded_full();
        let swatch = |id: gpui::ElementId, label: &'static str, ring: bool, dot: gpui::Div| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .aria_selected(ring)
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_2()
                .border_color(content(if ring { 0.8 } else { 0. }))
                .tab_index(0)
                .focus_visible(crate::primitives::focus_ring)
                .cursor_pointer()
                .child(dot)
        };
        div()
            .id("bot-color-options")
            .role(Role::Group)
            .aria_label("Color")
            .child(
                div()
                    .flex()
                    .justify_between()
                    .children(
                        bot::COLORS_BOT
                            .into_iter()
                            .enumerate()
                            .map(|(index, color)| {
                                swatch(
                                    ("bot-color", index).into(),
                                    COLOR_NAMES[index],
                                    self.bot.color == color,
                                    dot().bg(rgb(color)),
                                )
                                .debug_selector(move || format!("bot-color-{index}"))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.bot.color = color;
                                        this.custom_open = false;
                                        this.custom
                                            .update(cx, |picker, cx| picker.set_color(color, cx));
                                        this.changed(cx);
                                    },
                                ))
                            }),
                    )
                    .child(
                        swatch(
                            "bot-custom-color".into(),
                            "Custom color",
                            !preset || self.custom_open,
                            dot()
                                .relative()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .map(|d| {
                                    if preset {
                                        d.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .child(super::color_picker::spectrum()),
                                        )
                                    } else {
                                        d.bg(rgb(self.bot.color))
                                    }
                                })
                                .child(icon("pipette", 9.).relative().text_color(gpui::white())),
                        )
                        .debug_selector(|| "bot-custom-color".into())
                        .aria_expanded(self.custom_open)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.custom_open = !this.custom_open;
                            cx.notify();
                        })),
                    ),
            )
            .when(self.custom_open, |d| d.child(self.custom.clone()))
    }
}

fn option_cell(
    group: &'static str,
    index: usize,
    name: &'static str,
    selected: bool,
) -> Stateful<gpui::Div> {
    div()
        .id((group, index))
        .debug_selector(move || format!("{group}-{index}"))
        .role(Role::RadioButton)
        .aria_label(name)
        .aria_selected(selected)
        .flex_1()
        .min_w_0()
        .rounded_md()
        .border_1()
        .border_color(gpui::transparent_black())
        .flex()
        .items_center()
        .justify_center()
        .tab_index(0)
        .focus_visible(crate::primitives::focus_ring)
        .cursor_pointer()
        .map(|d| {
            if selected {
                d.bg(content(0.1)).border_color(content(0.2))
            } else {
                d.hover(|s| s.bg(content(0.06)))
            }
        })
}

impl gpui::Render for LookEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("bot-look-editor")
            .w_full()
            .flex()
            .flex_col()
            .gap_2p5()
            .map(|d| {
                if self.settings {
                    d.debug_selector(|| "bot-settings-look-picker".into())
                        .role(Role::Dialog)
                        .aria_label("Avatar and color")
                        .track_focus(&self.focus)
                        .p_3()
                } else {
                    d.pb_2().child(
                        div()
                            .debug_selector(|| "bot-options-name".into())
                            .px_2p5()
                            .py_1p5()
                            .rounded_lg()
                            .border_1()
                            .border_color(content(0.1))
                            .bg(content(0.05))
                            .text_size(px(13.))
                            .child(self.name.clone()),
                    )
                }
            })
            .child(self.stage(cx))
            .child(self.groups(cx))
            .child(self.options(cx))
            .child(self.colors(cx))
    }
}
